use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::{DataEnum, Expr};

use super::AllVariantsOptions;
use crate::{
    ConvertType, FieldNamer, FieldOp, FromAttrs, ParseAttrsError, TypeRef, convert_enum::{VariantContext, VariantName}, convert_struct::from::FromFieldOp,
};

enum FromVariantOp {
    Into { rename: Option<VariantName> },
    Default,
    Skip,
}

impl Default for FromVariantOp {
    fn default() -> Self {
        Self::Into { rename: None }
    }
}

impl FieldOp for FromVariantOp {
    type FieldContext = VariantContext<FromFieldOp>;
    type Member = VariantName;

    fn rename(
        mut self,
        rename_to: Option<VariantName>,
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

pub(super) fn derive_from_enum(
    FromAttrs { types }: &FromAttrs<VariantName>,
    subject: &ConvertType,
    data: &DataEnum,
    from_self: bool,
) -> TokenStream2 {
    let filter_path = if from_self { "from_self" } else { "from" };
    let variants =
        AllVariantsOptions::<FromVariantOp>::parse(data, filter_path, types);
    types
        .iter_with(subject, from_self)
        .map(|type_ref @ TypeRef { from, to, .. }| {
            let lines =
                variants.lines_n_fields(from_self, type_ref.into_path());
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
