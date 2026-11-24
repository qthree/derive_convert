use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{DataEnum, Expr, Ident};

use super::AllVariantsOptions;
use crate::{
    ConvertType, FieldNamer, FieldOp, ParseAttrsError, TryFromAttrs, TypeRef, convert_enum::{VariantContext, VariantName}, convert_struct::try_from::TryFromFieldOp,
};

enum TryFromVariantOp {
    Into { rename: Option<Ident> },
    Default,
    Skip,
}

impl Default for TryFromVariantOp {
    fn default() -> Self {
        Self::Into { rename: None }
    }
}

impl FieldOp for TryFromVariantOp {
    type FieldContext = VariantContext<TryFromFieldOp>;
    type Member = Ident;

    fn rename(
        mut self,
        rename_to: Option<Ident>,
    ) -> Result<Self, ParseAttrsError> {
        match &mut self {
            Self::Into { rename } => {
                *rename = rename_to;
                Ok(self)
            }
            _ if rename_to.is_none() => Ok(self),
            _ => Err(ParseAttrsError::CantRename),
        }
    }

    fn from_key_expr(key: &str, expr: Expr) -> Result<Self, ParseAttrsError> {
        Err(ParseAttrsError::unsupported_name_value(key, expr))
    }

    fn from_key(key: &str) -> Result<Self, ParseAttrsError> {
        Ok(match key {
            "default" => Self::Default,
            "skip" => Self::Skip,
            _ => return Err(ParseAttrsError::UnsupportedPath),
        })
    }

    fn quote<'a>(
        &'a self,
        namer: &mut FieldNamer<'a, Self>,
    ) -> Option<TokenStream2> {
        Some(match self {
            Self::Into { rename } => {
                super::quote_into(namer, rename)
            }
            Self::Default => {
                super::quote_default(namer)
            }
            Self::Skip => {
                return None;
            }
        })
    }
}

pub(super) fn derive_try_from_enum(
    TryFromAttrs { types, err_ty }: &TryFromAttrs<VariantName>,
    subject: &ConvertType,
    data: &DataEnum,
    from_self: bool,
) -> TokenStream2 {
    let filter_path = if from_self {
        "try_from_self"
    } else {
        "try_from"
    };
    let variants =
        AllVariantsOptions::<TryFromVariantOp>::parse(data, filter_path, types);
    types
        .iter_with(subject, from_self)
        .map(|type_ref @ TypeRef { from, to, .. }| {
            let lines =
                variants.lines_n_fields(from_self, type_ref.into_path());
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
