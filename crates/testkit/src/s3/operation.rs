//! What a request asks an S3 to do.
use crate::http::Request;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// `HEAD` of an object.
    Stat,
    Read,
    /// `PUT` of a whole object.
    Write,
    StartUpload,
    WritePart,
    CompleteUpload,
    AbortUpload,
    /// `DELETE` of an object.
    Delete,
}

impl Operation {
    pub(super) fn of(request: &Request) -> Self {
        let upload = parameter(request, "uploadId").is_some();
        match (request.method.as_str(), upload) {
            ("HEAD", _) => Self::Stat,
            ("PUT", false) => Self::Write,
            ("PUT", true) => Self::WritePart,
            ("POST", false) => Self::StartUpload,
            ("POST", true) => Self::CompleteUpload,
            ("DELETE", false) => Self::Delete,
            ("DELETE", true) => Self::AbortUpload,
            _ => Self::Read,
        }
    }

    pub(super) fn writes(self) -> bool {
        matches!(self, Self::Write | Self::WritePart)
    }

    pub(super) fn changes(self) -> bool {
        !matches!(self, Self::Stat | Self::Read)
    }

    /// Whether the request carries the headers of a new object.
    pub(super) fn creates(self) -> bool {
        matches!(self, Self::Write | Self::StartUpload)
    }
}

pub(super) fn parameter<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    let mut parameters = request.query.split('&');
    parameters.find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}
