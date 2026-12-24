//! What the client accepts as an answer: status 200 and a body within a limit.
use sirius_asset_core::Error;

/// A response with any status but 200 is an error; redirects are never followed.
pub(crate) fn status(response: &reqwest::Response) -> Result<(), Error> {
    if response.status() == reqwest::StatusCode::OK {
        Ok(())
    } else {
        Err(Error::Status(response.status().as_u16()))
    }
}
pub(crate) async fn bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Transport)? {
        if bytes.len() + chunk.len() > limit {
            return Err(Error::Size);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
