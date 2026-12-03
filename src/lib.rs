use std::{
    collections::{HashMap, hash_map::Entry},
    hash::Hash,
};

use proc_macro::TokenStream;
use proc_macro2::{Ident, TokenStream as TokenStream2};
use quote::{ToTokens, quote};
use syn::{
    Attribute, Data, DeriveInput, Expr, Lit, Member, Meta, MetaList,
    MetaNameValue, NestedMeta, Path, Type, TypePath, parse::Parse,
    parse_macro_input, spanned::Spanned,
};

mod convert_enum;
mod convert_struct;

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
            &parse_container_attrs(&input.attrs).expect(
                "Parse struct attributes to find paths from `try_from`",
            ),
            &input.ident,
            data,
        ),
        Data::Enum(data) => convert_enum::derive_convert_enum(
            &parse_container_attrs(&input.attrs)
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

impl ConvertType {
    fn parse(lit: &Lit) -> Result<Self, ParseAttrsError> {
        let ty: Type =
            lit_parse(lit).map_err(ParseAttrsError::UnsupportedType)?;
        match ty {
            Type::Path(path) => return Ok(path.into()),
            Type::Reference(ty) => {
                let ownership = if ty.mutability.is_some() {
                    Ownership::Mut
                } else {
                    Ownership::Ref
                };
                if let Type::Path(path) = *ty.elem {
                    return Ok(Self { path, ownership });
                }
            }
            _ => (),
        }
        Err(ParseAttrsError::UnsupportedType(lit.into()))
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

fn parse_container_attrs<M: MemberLike>(
    attrs: &[Attribute],
) -> Result<ContainerAttrs<M>, ParseAttrsError> {
    let attrs = ContainerAttrs {
        from: parse_try_from_attrs(attrs, "from", false)?,
        from_self: parse_try_from_attrs(attrs, "from_self", true)?,
        try_from: parse_try_from_attrs(attrs, "try_from", false)?,
        try_from_self: parse_try_from_attrs(attrs, "try_from_self", true)?,
    };
    if attrs.is_empty() {
        Err(ParseAttrsError::NothingToImplement)
    } else {
        Ok(attrs)
    }
}

struct MaybeFromAttrs<M> {
    types: Types<M>,
    err_ty: Option<Type>,
}

fn parse_try_from_attrs<T, M: MemberLike>(
    attrs: &[Attribute],
    filter_path: &str,
    from_self: bool,
) -> Result<Option<T>, ParseAttrsError>
where
    MaybeFromAttrs<M>: TryInto<T, Error = ParseAttrsError>,
{
    let mut types = HashMap::<TypeTag, AttrType<M>>::new();
    let mut err_ty = None;
    let iter = attrs
        .iter()
        .filter(|attr| path_eq_convert(&attr.path, filter_path));

    let mut attr_is_missing = true;

    for attr in iter {
        attr_is_missing = false;
        let meta = attr.parse_meta().map_err(|_| ParseAttrsError::ParseMeta)?;
        match meta {
            Meta::List(list) => {
                for nested in list.nested {
                    match nested {
                        NestedMeta::Meta(nested_meta) => match nested_meta {
                            Meta::NameValue(name_value)
                                if path_eq(&name_value.path, "Error") =>
                            {
                                let err: Type = lit_parse(&name_value.lit)
                                    .map_err(
                                        ParseAttrsError::UnsupportedErrLiteral,
                                    )?;
                                if let Some(_old_err) = err_ty.replace(err) {
                                    return Err(
                                        ParseAttrsError::DuplicateAttributes,
                                    );
                                }
                            }
                            Meta::NameValue(name_value) => {
                                let key = name_value
                                    .path
                                    .get_ident()
                                    .cloned()
                                    .ok_or(
                                        ParseAttrsError::UnsupportedStructure,
                                    )?;
                                let map = ConvertType::parse(&name_value.lit)?;
                                if let Some(_old_value) = types.insert(
                                    TypeTag(key),
                                    AttrType {
                                        ty: map,
                                        extra_foreign_fields: Default::default(
                                        ),
                                    },
                                ) {
                                    return Err(
                                        ParseAttrsError::DuplicateAttributes,
                                    );
                                }
                            }
                            Meta::List(list) => {
                                let key =
                                    list.path.get_ident().cloned().ok_or(
                                        ParseAttrsError::UnsupportedStructure,
                                    )?;
                                let mut map: Option<ConvertType> = None;
                                let mut extra_foreign_fields =
                                    ForeignFields::default();
                                for meta in list.nested {
                                    match meta {
                                        NestedMeta::Lit(lit) => {
                                            if map.replace(ConvertType::parse(&lit)?).is_some() {
                                                return Err(ParseAttrsError::DuplicateAttributes);
                                            }
                                        }
                                        NestedMeta::Meta(meta) => {
                                            match meta {
                                                Meta::List(list) if path_eq(&list.path, "ignore") => {
                                                    if from_self {
                                                        return Err(ParseAttrsError::UnsupportedStructure);
                                                    }
                                                    for nested in list.nested {
                                                        match nested {
                                                            NestedMeta::Lit(lit) => {
                                                                let field: M = lit_parse(&lit)
                                                                    .map_err(ParseAttrsError::UnsupportedKeyLiteral)?;
                                                                extra_foreign_fields.insert(field, ForeignAction::Ignored)?;
                                                            }
                                                            _ => return Err(ParseAttrsError::UnsupportedStructure),
                                                        }
                                                    }
                                                }
                                                Meta::List(list) if path_eq(&list.path, "default") => {
                                                    if !from_self {
                                                        return Err(ParseAttrsError::UnsupportedStructure);
                                                    }
                                                    for nested in list.nested {
                                                        match nested {
                                                            NestedMeta::Lit(lit) => {
                                                                let field: M = lit_parse(&lit)
                                                                    .map_err(ParseAttrsError::UnsupportedKeyLiteral)?;
                                                                extra_foreign_fields.insert(field, ForeignAction::Default)?;
                                                            }
                                                            _ => return Err(ParseAttrsError::UnsupportedStructure),
                                                        }
                                                    }
                                                }
                                                _ => return Err(ParseAttrsError::UnsupportedStructure),
                                            }
                                        }
                                    }
                                }
                                match map {
                                    None => {
                                        return Err(ParseAttrsError::UnsupportedStructure);
                                    }
                                    Some(map) => {
                                        if let Some(_old_value) = types.insert(
                                            TypeTag(key),
                                            AttrType {
                                                ty: map,
                                                extra_foreign_fields,
                                            },
                                        ) {
                                            return Err(ParseAttrsError::DuplicateAttributes);
                                        }
                                    }
                                }
                            }
                            _ => {
                                return Err(
                                    ParseAttrsError::UnsupportedStructure,
                                );
                            }
                        },
                        _ => return Err(ParseAttrsError::UnsupportedStructure),
                    }
                }
            }
            _ => return Err(ParseAttrsError::UnsupportedStructure),
        }
    }
    if attr_is_missing {
        return Ok(None);
    }
    if types.is_empty() {
        return Err(ParseAttrsError::NoPaths);
    }
    Ok(Some(
        MaybeFromAttrs {
            err_ty,
            types: Types(types),
        }
        .try_into()?,
    ))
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

fn parse_field_attrs<FO: FieldOp>(
    attrs: &[Attribute],
    filter_path: &str,
) -> Result<FieldAttrs<FO>, ParseAttrsError> {
    let mut map = HashMap::new();
    let mut with = None::<FO>;
    let mut with_rename = None;
    let iter = attrs
        .iter()
        .filter(|attr| path_eq_convert(&attr.path, filter_path));

    for attr in iter {
        let meta = attr.parse_meta().map_err(|_| ParseAttrsError::ParseMeta)?;
        match meta {
            Meta::List(list) => {
                for nested in list.nested {
                    match nested {
                        NestedMeta::Meta(nested_meta) => {
                            match nested_meta {
                                Meta::NameValue(name_value) => {
                                    if let Some(_old_with) = with.replace(
                                        map_from_name_value(&name_value)?,
                                    ) {
                                        return Err(ParseAttrsError::DuplicateAttributes);
                                    }
                                }
                                Meta::Path(path) => {
                                    if let Some(_old_with) =
                                        with.replace(map_from_path(&path)?)
                                    {
                                        return Err(ParseAttrsError::DuplicateAttributes);
                                    }
                                }
                                Meta::List(list) => {
                                    if let Some(key) =
                                        list.path.get_ident().cloned()
                                    {
                                        if &key == "rename" {
                                            let ident =
                                                single_lit_from_meta_list(
                                                    &list,
                                                )?;
                                            if let Some(_old_rename) =
                                                with_rename.replace(ident)
                                            {
                                                return Err(ParseAttrsError::DuplicateAttributes);
                                            }
                                        } else {
                                            let with =
                                                map_from_meta_list(&list)?;
                                            if let Some(_old_value) =
                                                map.insert(TypeTag(key), with)
                                            {
                                                return Err(ParseAttrsError::DuplicateAttributes);
                                            }
                                        }
                                    } else {
                                        return Err(ParseAttrsError::UnsupportedStructure);
                                    }
                                }
                            }
                        }
                        _ => return Err(ParseAttrsError::UnsupportedStructure),
                    }
                }
            }
            _ => return Err(ParseAttrsError::UnsupportedStructure),
        }
    }
    Ok(FieldAttrs {
        map,
        with: with.unwrap_or_default().rename(with_rename)?,
    })
}

#[derive(Debug)]
#[expect(dead_code)]
enum ParseAttrsError {
    UnsupportedStructure,
    ParseMeta,
    NoPaths,
    DuplicateAttributes,
    ConflictingAttributes,
    NoErrType,
    UnnecessaryErrType,
    UnsupportedErrLiteral(LitParseError),
    UnsupportedKeyLiteral(LitParseError),
    UnsupportedType(LitParseError),
    UnsupportedExpressionLiteral(LitParseError),
    NothingToImplement,
    UnsupportedNameValue { name: String, value: String },
    UnsupportedPath,
    CantRename,
}

impl ParseAttrsError {
    fn unsupported_name_value(name: impl Into<String>, value: Expr) -> Self {
        Self::UnsupportedNameValue {
            name: name.into(),
            value: value.to_token_stream().to_string(),
        }
    }
}

fn map_from_meta_list<FO: FieldOp>(
    meta_list: &MetaList,
) -> Result<FO, ParseAttrsError> {
    let mut map = None::<FO>;
    let mut rename = None;
    for nested in &meta_list.nested {
        match nested {
            NestedMeta::Meta(meta) => match kv_from_meta(meta)? {
                KeyValue::Map(value) => {
                    if let Some(_old_value) = map.replace(value) {
                        return Err(ParseAttrsError::UnsupportedStructure);
                    }
                }
                KeyValue::Rename(value) => {
                    if let Some(_old_value) = rename.replace(value) {
                        return Err(ParseAttrsError::DuplicateAttributes);
                    }
                }
            },
            _ => return Err(ParseAttrsError::UnsupportedStructure),
        }
    }
    map.unwrap_or_default().rename(rename)
}

enum KeyValue<FO: FieldOp> {
    Rename(FO::Member),
    Map(FO),
}

fn map_from_name_value<FO: FieldOp>(
    name_value: &MetaNameValue,
) -> Result<FO, ParseAttrsError> {
    let ident = name_value
        .path
        .get_ident()
        .ok_or(ParseAttrsError::UnsupportedStructure)?;
    let expr: Expr = lit_parse(&name_value.lit)
        .map_err(ParseAttrsError::UnsupportedExpressionLiteral)?;
    let key = ident.to_string();
    FO::from_key_expr(&key, expr)
}

fn map_from_path<FO: FieldOp>(path: &Path) -> Result<FO, ParseAttrsError> {
    let ident = path
        .get_ident()
        .ok_or(ParseAttrsError::UnsupportedStructure)?;
    let key = ident.to_string();
    FO::from_key(&key)
}

fn kv_from_meta<FO: FieldOp>(
    meta: &Meta,
) -> Result<KeyValue<FO>, ParseAttrsError> {
    Ok(KeyValue::Map(match meta {
        Meta::NameValue(name_value) => map_from_name_value(name_value)?,
        Meta::Path(path) => map_from_path(path)?,
        Meta::List(list) => {
            if let Some(key) = list.path.get_ident().cloned() {
                if &key == "rename" {
                    let member = single_lit_from_meta_list(list)?;
                    return Ok(KeyValue::Rename(member));
                }
            }
            return Err(ParseAttrsError::UnsupportedStructure);
        }
    }))
}

fn ident_from_meta(meta: &Meta) -> Result<&Ident, ParseAttrsError> {
    match meta {
        Meta::Path(path) => path
            .get_ident()
            .ok_or(ParseAttrsError::UnsupportedStructure),
        _ => Err(ParseAttrsError::UnsupportedStructure),
    }
}

fn path_eq(path: &Path, str: &str) -> bool {
    path.get_ident()
        .map(|ident| ident == str)
        .unwrap_or_default()
}

fn path_eq_convert(path: &Path, str: &str) -> bool {
    path_eq(path, str)
    /*
    let mut iter = path.segments.iter();
    matches!(
        iter.next(),
        Some(convert) if convert.arguments.is_none() && &convert.ident == "convert"
    )
    && matches!(
        (iter.next(), iter.next()),
        (Some(segment), None) if segment.arguments.is_none() && &segment.ident == str
    )
    */
}

fn _single_meta_from_meta_list(
    meta_list: &MetaList,
) -> Result<&Meta, ParseAttrsError> {
    if meta_list.nested.len() != 1 {
        return Err(ParseAttrsError::UnsupportedStructure);
    }
    let nested_meta = meta_list.nested.iter().next().unwrap();
    match nested_meta {
        NestedMeta::Meta(nested_meta) => Ok(nested_meta),
        _ => Err(ParseAttrsError::UnsupportedStructure),
    }
}

fn single_lit_from_meta_list<T: Parse + From<Ident>>(
    meta_list: &MetaList,
) -> Result<T, ParseAttrsError> {
    if meta_list.nested.len() != 1 {
        return Err(ParseAttrsError::UnsupportedStructure);
    }
    let nested_meta = meta_list.nested.iter().next().unwrap();
    Ok(match nested_meta {
        NestedMeta::Meta(nested_meta) => {
            ident_from_meta(nested_meta)?.clone().into()
        }
        NestedMeta::Lit(lit) => lit_parse(lit)
            .ok()
            .ok_or(ParseAttrsError::UnsupportedStructure)?,
    })
}

#[derive(Debug)]
#[expect(dead_code)]
struct LitParseError(String);

impl From<&Lit> for LitParseError {
    fn from(lit: &Lit) -> Self {
        Self(lit.to_token_stream().to_string())
    }
}

fn lit_parse<T: Parse>(lit: &Lit) -> Result<T, LitParseError> {
    if let Lit::Str(lit_str) = lit {
        lit_str.parse().ok()
    } else {
        None
    }
    .ok_or_else(|| lit.into())
}
