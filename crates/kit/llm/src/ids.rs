//! Identificadores opacos.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! id_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Cria o identificador.
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// Valor como `&str`.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self::new(value)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

id_newtype!(
    /// Identifica um provider (`"openai"`, `"openrouter"`, `"gemini"`…); escolhido pelo chamador.
    ProviderId
);
id_newtype!(
    /// Identifica um modelo dentro de um provider (ex.: `"gemini-2.5-flash"`).
    ModelId
);
