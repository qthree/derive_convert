use std::{
    collections::{HashMap, hash_map::Entry},
    hash::Hash,
};

use proc_macro::TokenStream;
use proc_macro2::{Ident, TokenStream as TokenStream2};
use quote::{ToTokens, quote};
use syn::{
    Data, DeriveInput, Expr, Member, Type, TypePath, parse::Parse,
    parse_macro_input, spanned::Spanned,
};

use crate::parse::ParseAttrsError;

mod convert_enum;
mod convert_struct;
mod parse;

#[proc_macro_derive(
    Convert,
    attributes(from, from_self, try_from, try_from_self)
)]
pub fn derive_convert(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    if !input.generics.params.is_empty() {
        unimplemented!("Generics are not supported!");
    }

    match &input.data {
        Data::Struct(data) => convert_struct::derive_convert_struct(
            &ContainerAttrs::parse(&input.attrs).expect(
                "Parse struct attributes to find paths from `try_from`",
            ),
            &input.ident,
            data,
        ),
        Data::Enum(data) => convert_enum::derive_convert_enum(
            &ContainerAttrs::parse(&input.attrs)
                .expect("Parse enum attributes to find paths from `try_from`"),
            &input.ident,
            data,
        ),
        Data::Union(_) => unimplemented!("Unions are not supported!"),
    }
    .into()
}

type Subject = Ident;

#[derive(Debug, PartialEq, Eq, Hash)]
struct TypeTag(Ident);

struct FieldNamer<'a, FO: FieldOp> {
    from_self: bool,
    name: &'a FO::Member,
    foreign_fields: &'a mut ForeignFields<FO::Member>,
    type_ref: TypeRef<'a, FO::Member>,
    context: &'a FO::FieldContext,
}

impl<'a, FO: FieldOp> FieldNamer<'a, FO> {
    fn with<I: Into<Option<&'a FO::Member>>>(
        &mut self,
        rename: I,
    ) -> FieldMapping<FO::Member> {
        //syn::Index { index: self.name_slot.err().unwrap(), span: self.name.span() };
        let rename = rename.into().unwrap_or(self.name);
        let (this, other) = if self.from_self {
            (rename, self.name)
        } else {
            (self.name, rename)
        };
        let index = self.foreign_fields.used(other.clone()).unwrap();
        FieldMapping {
            this: this.clone(),
            other: FO::make_alias(index, other.clone()),
        }
    }

    fn ignore<I: Into<Option<&'a FO::Member>>>(&mut self, rename: I) {
        let rename = rename.into().unwrap_or(self.name);
        let other = if self.from_self { self.name } else { rename };
        self.foreign_fields.ignore(other.clone()).unwrap();
    }
}

struct FieldMapping<M> {
    this: M,
    other: M,
    //alias: Ident,
}

struct ContainerAttrs<M> {
    from: Option<FromAttrs<M>>,
    from_self: Option<FromAttrs<M>>,
    try_from: Option<TryFromAttrs<M>>,
    try_from_self: Option<TryFromAttrs<M>>,
}
impl<M> ContainerAttrs<M> {
    fn is_empty(&self) -> bool {
        self.from.is_none()
            && self.from_self.is_none()
            && self.try_from.is_none()
            && self.try_from_self.is_none()
    }
}

struct TryFromAttrs<M> {
    types: Types<M>,
    err_ty: Type,
}

struct FromAttrs<M> {
    types: Types<M>,
}

struct Types<M>(HashMap<TypeTag, AttrType<M>>);

#[derive(Clone)]
struct ForeignFields<M> {
    map: HashMap<M, ForeignField>,
    list: Vec<M>,
}

#[derive(Clone)]
struct ForeignField {
    action: ForeignAction,
    index: Option<usize>,
}

impl<M> Default for ForeignFields<M> {
    fn default() -> Self {
        Self {
            map: Default::default(),
            list: Default::default(),
        }
    }
}

impl<M> ForeignFields<M> {
    fn enumerables(&self) -> impl Clone + ExactSizeIterator<Item = &M> {
        self.list.iter()
    }

    fn actions(
        &self,
        filter: impl Fn(&ForeignAction) -> bool,
    ) -> impl Iterator<Item = &M> {
        self.map
            .iter()
            .filter(move |(_, f)| filter(&f.action))
            .map(|(k, _)| k)
    }

    fn defaults(&self) -> impl Iterator<Item = &M> {
        self.actions(ForeignAction::is_default)
    }

    fn ignoreds(&self) -> impl Iterator<Item = &M> {
        self.actions(ForeignAction::is_ignored)
    }
}

impl<M: Eq + std::hash::Hash + Spanned + Clone> ForeignFields<M> {
    fn insert(
        &mut self,
        field: M,
        action: ForeignAction,
    ) -> Result<Option<usize>, ParseAttrsError> {
        match self.map.entry(field.clone()) {
            Entry::Vacant(entry) => {
                let index = if action.is_used() {
                    let index = self.list.len();
                    self.list.push(field);
                    Some(index)
                } else {
                    None
                };
                entry.insert(ForeignField { index, action });
                Ok(index)
            }
            Entry::Occupied(entry) => {
                let value = entry.get();
                if value.action != action || action != ForeignAction::Used {
                    Err(ParseAttrsError::ConflictingAttributes)
                } else {
                    Ok(value.index)
                }
            }
        }
    }

    fn used(&mut self, field: M) -> Result<usize, ParseAttrsError> {
        self.insert(field, ForeignAction::Used)
            .transpose()
            .expect("can't be without index")
    }

    fn ignore(&mut self, field: M) -> Result<(), ParseAttrsError> {
        self.insert(field, ForeignAction::Ignored)?;
        Ok(())
    }
}

struct ConvertType {
    path: TypePath,
    ownership: Ownership,
}
impl From<TypePath> for ConvertType {
    fn from(path: TypePath) -> Self {
        Self {
            path,
            ownership: Ownership::Owned,
        }
    }
}
impl From<Subject> for ConvertType {
    fn from(subject: Subject) -> Self {
        TypePath {
            qself: None,
            path: subject.clone().into(),
        }
        .into()
    }
}
impl ToTokens for ConvertType {
    fn to_tokens(&self, tokens: &mut TokenStream2) {
        self.ownership.to_tokens(tokens);
        self.path.to_tokens(tokens);
    }
}

struct AttrType<M> {
    ty: ConvertType,
    extra_foreign_fields: ForeignFields<M>,
}

#[derive(PartialEq, Clone)]
enum ForeignAction {
    Ignored,
    Default,
    Used,
}
impl ForeignAction {
    fn is_used(&self) -> bool {
        matches!(self, Self::Used)
    }

    fn is_default(&self) -> bool {
        matches!(self, Self::Default)
    }

    fn is_ignored(&self) -> bool {
        matches!(self, Self::Ignored)
    }
}

impl<M> Types<M> {
    fn iter_with<'a>(
        &'a self,
        subject: &'a ConvertType,
        from_self: bool,
    ) -> impl Iterator<Item = ConverTypeRef<'a, M>> {
        self.0.iter().map(move |(key, object)| {
            let (from, to) = if from_self {
                (subject, &object.ty)
            } else {
                (&object.ty, subject)
            };
            TypeRef {
                key,
                from,
                to,
                extra_foreign_fields: &object.extra_foreign_fields,
            }
        })
    }
}

/// impl (Try)From<`from`> for `to`
struct TypeRef<'a, M, T = TypePath> {
    key: &'a TypeTag,
    from: &'a T,
    to: &'a T,
    extra_foreign_fields: &'a ForeignFields<M>,
}

type ConverTypeRef<'a, M> = TypeRef<'a, M, ConvertType>;

impl<'a, M> ConverTypeRef<'a, M> {
    fn into_path(self) -> TypeRef<'a, M> {
        let Self {
            key,
            from,
            to,
            extra_foreign_fields,
        } = self;
        TypeRef {
            key,
            from: &from.path,
            to: &to.path,
            extra_foreign_fields,
        }
    }
}

impl<'a, M, T> Copy for TypeRef<'a, M, T> {}

impl<'a, M, T> Clone for TypeRef<'a, M, T> {
    fn clone(&self) -> Self {
        *self
    }
}

struct MaybeFromAttrs<M> {
    types: Types<M>,
    err_ty: Option<Type>,
}

impl<M> TryFrom<MaybeFromAttrs<M>> for TryFromAttrs<M> {
    type Error = ParseAttrsError;

    fn try_from(
        MaybeFromAttrs { err_ty, types }: MaybeFromAttrs<M>,
    ) -> Result<Self, Self::Error> {
        if let Some(err_ty) = err_ty {
            Ok(Self { types, err_ty })
        } else {
            Err(ParseAttrsError::NoErrType)
        }
    }
}
impl<M> TryFrom<MaybeFromAttrs<M>> for FromAttrs<M> {
    type Error = ParseAttrsError;

    fn try_from(
        MaybeFromAttrs { err_ty, types }: MaybeFromAttrs<M>,
    ) -> Result<Self, Self::Error> {
        if let Some(_err_ty) = err_ty {
            Err(ParseAttrsError::UnnecessaryErrType)
        } else {
            Ok(Self { types })
        }
    }
}

struct FieldAttrs<FO> {
    map: HashMap<TypeTag, FO>,
    with: FO,
}
impl<FO> FieldAttrs<FO> {
    fn check(&self, types: &Types<FO::Member>)
    where
        FO: FieldOp,
    {
        for key in self.map.keys() {
            if !types.0.contains_key(key) {
                panic!("There is no such 'try_from' key as {:?}", key);
            }
        }
    }

    fn map_for(&self, key: &TypeTag) -> &FO {
        if let Some(map) = self.map.get(key) {
            map
        } else {
            &self.with
        }
    }
}

type MapType = Expr;

#[derive(Debug, Clone, Copy)]
enum Ownership {
    Owned,
    Ref,
    Mut,
}

impl Ownership {
    fn map_op(self, expr: Expr) -> MapOp {
        MapOp {
            expr,
            rename: None,
            map_ref: self,
        }
    }
}

impl ToTokens for Ownership {
    fn to_tokens(&self, tokens: &mut TokenStream2) {
        tokens.extend(match self {
            Ownership::Owned => return,
            Ownership::Ref => quote!(&),
            Ownership::Mut => quote!(&mut),
        });
    }
}

pub(crate) struct MapOp {
    expr: MapType,
    rename: Option<Member>,
    map_ref: Ownership,
}

impl MapOp {
    fn quote<'a, FO: FieldOp<Member = Member>>(
        &'a self,
        namer: &mut FieldNamer<'a, FO>,
    ) -> TokenStream2 {
        let Self {
            expr,
            rename,
            map_ref,
        } = self;
        let FieldMapping { this, other } = namer.with(rename);
        quote!(#this: (#expr)(#map_ref #other))
    }
}

#[derive(Default)]
pub(crate) struct IntoOp {
    rename: Option<Member>,
}

impl IntoOp {
    fn quote<'a, FO: FieldOp<Member = Member>>(
        &'a self,
        namer: &mut FieldNamer<'a, FO>,
        _try: bool,
    ) -> TokenStream2 {
        let FieldMapping { this, other } = namer.with(&self.rename);
        if _try {
            quote!(#this: #other.try_into())
        } else {
            quote!(#this: #other.into())
        }
    }
}

trait MemberLike: Parse + From<Ident> + Clone + Spanned + Eq + Hash {}

impl<T: Parse + From<Ident> + Clone + Spanned + Eq + Hash> MemberLike for T {}

trait FieldOp: Sized + Default {
    type FieldContext;
    type Member: MemberLike;
    fn rename(
        self,
        rename_to: Option<Self::Member>,
    ) -> Result<Self, ParseAttrsError>;

    fn from_key_expr(key: &str, expr: Expr) -> Result<Self, ParseAttrsError>;

    fn from_key(key: &str) -> Result<Self, ParseAttrsError>;

    fn quote<'a>(
        &'a self,
        namer: &mut FieldNamer<'a, Self>,
    ) -> Option<TokenStream2>;

    fn make_alias(_index: usize, member: Self::Member) -> Self::Member {
        member
    }
}

enum KeyValue<FO: FieldOp> {
    Rename(FO::Member),
    Map(FO),
}
