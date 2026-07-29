impl Type {
    pub fn display(&self) -> String {
        match self {
            Self::Int => "int".into(),
            Self::Double => "double".into(),
            Self::Bool => "bool".into(),
            Self::Char => "char".into(),
            Self::String => "String".into(),
            Self::Void => "void".into(),
            Self::Null => "null".into(),
            Self::Nullable(inner) => format!("{}?", inner.display()),
            Self::Class(name, arguments) => {
                if arguments.is_empty() {
                    name.clone()
                } else {
                    format!(
                        "{}<{}>",
                        name,
                        arguments
                            .iter()
                            .map(Type::display)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            Self::TypeParameter(name) => name.clone(),
            Self::Function {
                return_type,
                parameters,
            } => format!(
                "{} Function({})",
                return_type.display(),
                parameters
                    .iter()
                    .map(Type::display)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Error => "<error>".into(),
        }
    }

    fn is_numeric(&self) -> bool {
        matches!(self, Self::Int | Self::Double)
    }
}

