use proc_macro2::{TokenStream as TokenStream2};
use quote::quote;
use syn::{DataStruct, Expr, Member, Token, Type, TypePath};

use super::AllFieldsOptions;
use crate::{
    ConvertType, FieldMapping, FieldNamer, FieldOp, FromAttrs, IntoOp, MapOp, MapType, Ownership, ParseAttrsError, TypeRef,
};

pub(crate) enum FromFieldOp {
    Map(MapOp),
    New(MapType),
    Into(IntoOp),
    Default,
    Skip,
}

impl FromFieldOp {
    pub(crate) fn quote<'a, FO: FieldOp<Member = Member>>(&'a self, namer: &mut FieldNamer<'a, FO>) -> Option<TokenStream2> {
        let name = namer.name;
        Some(match self {
            FromFieldOp::Map (op) => {
                op.quote(namer)
            }
            FromFieldOp::New(expr) => {
                quote!(#name: (#expr)())
            }
            FromFieldOp::Into (op)=> {
                op.quote(namer, false)
            }
            FromFieldOp::Default => {
                quote!(#name: Default::default())
            }
            FromFieldOp::Skip => {
                namer.ignore(None);
                return None;
            }
        })
    }
}

impl Default for FromFieldOp {
    fn default() -> Self {
        Self::Into(Default::default())
    }
}

impl FieldOp for FromFieldOp {
    type FieldContext = ();
    type Member = Member;

    fn rename(
        mut self,
        rename_to: Option<Member>,
    ) -> Result<Self, ParseAttrsError> {
        match &mut self {
            Self::Map(MapOp { rename, .. }) | Self::Into (IntoOp { rename }) => {
                *rename = rename_to;
                Ok(self)
            }
            _ if rename_to.is_none() => Ok(self),
            _ => Err(ParseAttrsError::CantRename),
        }
    }

    fn from_key_expr(key: &str, expr: Expr) -> Result<Self, ParseAttrsError> {
        Ok(match key {
            "map" => Self::Map(Ownership::Owned.map_op(expr)),
            "map_ref" => Self::Map(Ownership::Ref.map_op(expr)),
            "map_mut" => Self::Map(Ownership::Mut.map_op(expr)),
            "new" => Self::New(expr),
            _ => return Err(ParseAttrsError::unsupported_name_value(key, expr)),
        })
    }

    fn from_key(key: &str) -> Result<Self, ParseAttrsError> {
        Ok(match key {
            "default" => Self::Default,
            "skip" => Self::Skip,
            _ => return Err(ParseAttrsError::UnsupportedPath),
        })
    }

    fn quote<'a>(&'a self, namer: &mut FieldNamer<'a, Self>) -> Option<TokenStream2> {
        self.quote(namer)
    }

    fn make_alias(index: usize, member: Self::Member) -> Self::Member {
        super::make_alias(index, member)
    }
}

pub(super) fn derive_from_struct(
    container_attrs: &FromAttrs<Member>,
    subject: &ConvertType,
    data: &DataStruct,
    from_self: bool,
) -> TokenStream2 {
    let filter_path = if from_self { "from_self" } else { "from" };
    let FromAttrs { types } = container_attrs;
    let fields = AllFieldsOptions::<FromFieldOp>::parse(
        &data.fields,
        filter_path,
        types,
    );

    types
        .iter_with(subject, from_self)
        .map(|type_ref @ TypeRef { from, to, .. }| {
            let lines =
                fields.lines_n_fields(from_self, type_ref.into_path());
            quote! {
                impl std::convert::From<#from> for #to {
                    fn from(value: #from) -> #to {
                        match value {
                            #lines
                        }
                    }
                }
            }
        })
        .collect()
}
