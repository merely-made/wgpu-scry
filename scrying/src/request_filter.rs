use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum RequestKind {
    Page,
    Frame,
    Script,
    Style,
    Image,
    Font,
    Media,
    Data,
    Socket,
    Ping,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PageRequest {
    pub url: String,
    pub method: String,
    pub kind: RequestKind,
    pub page: Option<String>,
    pub asker: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum RequestDecision {
    #[default]
    Allow,
    Block,
    Redirect(String),
}

pub type RequestFilterFn = Arc<dyn Fn(&PageRequest) -> RequestDecision + Send + Sync + 'static>;
