//! The executable target a build is for.

/// One output format. The code generator and the ABI do not depend on it; only
/// the runtime's few operating-system calls and the linker do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    Windows,
    Linux,
}

impl Target {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "windows" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}
