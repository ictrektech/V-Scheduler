use serde::{Deserialize, Serialize};

pub const ROLES: [(&str, u16); 3] = [("qa", 43034), ("embedding", 43134), ("rerank", 43234)];
pub const HUB_PORT: u16 = 43005;
pub const LABEL: &str = "com.ictrek.v-scheduler.ollama-node";
pub const PROFILES: [&str; 7] = [
    "amd-cpu",
    "amd-cuda",
    "arm-cpu",
    "arm-cuda",
    "jetson-orin",
    "jetson-thor",
    "dgx-spark",
];

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Images {
    pub scheduler: String,
    pub ollama: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    pub owner: String,
    pub profile: String,
    pub images: Images,
    #[serde(default)]
    pub hf_mirror: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Managed,
    Existing,
}

impl Placement {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Managed => "managed",
            Self::Existing => "existing",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub placement: Placement,
    pub running: bool,
    pub nfs: bool,
}

pub fn owner_valid(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn nvidia(profile: &str) -> bool {
    !matches!(profile, "amd-cpu" | "arm-cpu")
}

pub fn service_suffix(profile: &str) -> Option<&'static str> {
    Some(match profile {
        "amd-cpu" => "amd-without-cuda",
        "amd-cuda" => "amd",
        "arm-cpu" => "arm-without-cuda",
        "arm-cuda" => "arm",
        "jetson-orin" => "l4t",
        "jetson-thor" | "dgx-spark" => "thor-spark",
        _ => return None,
    })
}
