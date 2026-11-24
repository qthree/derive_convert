use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens as _, quote};
use syn::{DataStruct, Expr, Member};

use super::AllFieldsOptions;
use crate::{
    ConvertType, FieldNamer, FieldOp, IntoOp, MapOp, Ownership, ParseAttrsError, TryFromAttrs, TypeRef, convert_struct::from::FromFieldOp,
};

pub(crate) enum TryFromFieldOp {
    Unfallible(FromFieldOp),
    TryMap(MapOp),
    TryInto(IntoOp),
}

fn with_question(mut tokens: TokenStream2) -> TokenStream2 {
    syn::token::Question::default().to_tokens(&mut tokens);
    tokens
}

impl Default for TryFromFieldOp {
    fn default() -> Self {
        Self::TryInto(Default::default())
    }
}

impl FieldOp for TryFromFieldOp {
    type FieldContext = ();
    type Member = Member;

    fn rename(
        mut self,
        rename_to: Option<Member>,
    ) -> Result<Self, ParseAttrsError> {
        match &mut self {
            Self::Unfallible(FromFieldOp::Map(MapOp { rename, .. }) | FromFieldOp::Into (IntoOp { rename }))
            | Self::TryMap(MapOp { rename, .. }) | Self::TryInto (IntoOp { rename })=> {
                *rename = rename_to;
                Ok(self)
            }
            _ if rename_to.is_none() => Ok(self),
            _ => Err(ParseAttrsError::CantRename),
        }
    }

    fn from_key_expr(key: &str, expr: Expr) -> Result<Self, ParseAttrsError> {
        Ok(match key {
            "try_map" => Self::TryMap(Ownership::Owned.map_op(expr)),
            "try_map_ref" => Self::TryMap(Ownership::Ref.map_op(expr)),
            "try_map_mut" => Self::TryMap(Ownership::Mut.map_op(expr)),
            _ => Self::Unfallible(FromFieldOp::from_key_expr(key, expr)?)
        })
    }

    fn from_key(key: &str) -> Result<Self, ParseAttrsError> {
        FromFieldOp::from_key(key).map(Self::Unfallible)
    }

    fn quote<'a>(&'a self, namer: &mut FieldNamer<'a, Self>) -> Option<TokenStream2> {
        Some(match self {
            TryFromFieldOp::TryMap(op) => {
                with_question(op.quote(namer))
            }
            TryFromFieldOp::TryInto(op) => {
                with_question(op.quote(namer, true))
            }
            TryFromFieldOp::Unfallible(op) => {
                return op.quote(namer)
            }
        })
    }

    fn make_alias(index: usize, member: Self::Member) -> Self::Member {
        super::make_alias(index, member)
    }
}

pub(super) fn derive_try_from_struct(
    container_attrs: &TryFromAttrs<Member>,
    subject: &ConvertType,
    data: &DataStruct,
    from_self: bool,
) -> TokenStream2 {
    let filter_path = if from_self {
        "try_from_self"
    } else {
        "try_from"
    };
    let TryFromAttrs { types, err_ty } = container_attrs;
    let fields = AllFieldsOptions::<TryFromFieldOp>::parse(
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
                impl std::convert::TryFrom<#from> for #to {
                    type Error = #err_ty;

                    fn try_from(value: #from) -> Result<#to, Self::Error> {
                        Ok(match value {
                            #lines
                        })
                    }
                }
            }
        })
        .collect()
}
