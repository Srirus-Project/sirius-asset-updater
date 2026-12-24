//! AWS Signature Version 4 as the service checks it, written after its specification and without the
//! library that signs the requests.
use crate::{http::Request, sha256};
use sha2::{Digest, Sha256};

const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const UNSIGNED: &str = "UNSIGNED-PAYLOAD";

/// Whether `request` carries the signature of this pair of keys, and the signature covers the host,
/// every `x-amz-*` header and, unless the client says otherwise, the body.
pub(super) fn verify(request: &Request, access_key: &str, secret_key: &str) -> bool {
    let header = |name| request.header(name).unwrap_or_default();
    let Some((credential, signed, signature)) = authorization(header("authorization")) else {
        return false;
    };
    let Some((key, scope)) = credential.split_once('/') else {
        return false;
    };
    let scoped = matches!(
        scope.split('/').collect::<Vec<_>>()[..],
        [day, _, "s3", "aws4_request"] if header("x-amz-date").split('T').next() == Some(day)
    );
    let covers = |name: &str| signed.split(';').any(|covered| covered == name);
    let mut names = request.headers.iter().map(|(name, _)| name);
    let covered = covers("host") && names.all(|name| !name.starts_with("x-amz-") || covers(name));
    let digest = header("x-amz-content-sha256");
    let intact = digest == UNSIGNED || digest == sha256(&request.body);
    let expected = sign(request, signed, scope, secret_key);
    key == access_key && scoped && covered && intact && signature == expected
}

/// Credential, names of the signed headers and signature.
fn authorization(header: &str) -> Option<(&str, &str, &str)> {
    let mut fields = header.strip_prefix(ALGORITHM)?.split(',').map(str::trim);
    Some((
        fields.next()?.strip_prefix("Credential=")?,
        fields.next()?.strip_prefix("SignedHeaders=")?,
        fields.next()?.strip_prefix("Signature=")?,
    ))
}

/// The signature over the headers named in `signed`, for `scope`: day, region, service and
/// `aws4_request`.
pub(super) fn sign(request: &Request, signed: &str, scope: &str, secret_key: &str) -> String {
    let header = |name| request.header(name).unwrap_or_default();
    let headers: String = signed
        .split(';')
        .map(|name| format!("{name}:{}\n", header(name).trim()))
        .collect();
    let canonical = format!(
        "{}\n{}\n{}\n{headers}\n{signed}\n{}",
        request.method,
        canonical_path(&request.path),
        canonical_query(&request.query),
        header("x-amz-content-sha256"),
    );
    let time = header("x-amz-date");
    let digest = sha256(canonical.as_bytes());
    let text = format!("{ALGORITHM}\n{time}\n{scope}\n{digest}");
    let secret = format!("AWS4{secret_key}").into_bytes();
    let key = scope
        .split('/')
        .fold(secret, |key, part| hmac(&key, part).into());
    hex::encode(hmac(&key, &text))
}

/// S3 escapes everything but letters, digits, `-`, `.`, `_`, `~` and slashes. What the client has
/// escaped stays as it is.
fn canonical_path(path: &str) -> String {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~/%".contains(&byte);
    path.bytes()
        .map(|byte| match plain(byte) {
            true => char::from(byte).to_string(),
            false => format!("%{byte:02X}"),
        })
        .collect()
}

/// The parameters in the order of their names, each with an equals sign.
fn canonical_query(query: &str) -> String {
    let parameters = query.split('&').filter(|parameter| !parameter.is_empty());
    let mut parameters: Vec<_> = parameters
        .map(|parameter| parameter.split_once('=').unwrap_or((parameter, "")))
        .collect();
    parameters.sort_unstable();
    let parameters = parameters
        .iter()
        .map(|(name, value)| format!("{name}={value}"));
    parameters.collect::<Vec<_>>().join("&")
}

/// HMAC-SHA-256 of RFC 2104.
fn hmac(key: &[u8], text: &str) -> [u8; 32] {
    let digest = Sha256::digest(key);
    let key = if key.len() > 64 { &digest[..] } else { key };
    let pad = |mask: u8| {
        let mut block = [mask; 64];
        block
            .iter_mut()
            .zip(key)
            .for_each(|(byte, key)| *byte ^= key);
        block
    };
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(text);
    let outer = Sha256::new().chain_update(pad(0x5c));
    outer.chain_update(inner.finalize()).finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key pair and the requests are the published examples of the Amazon S3 API reference,
    /// "Authenticating Requests: Using the Authorization Header". They belong to no account.
    const ACCESS_KEY: &str = "AKIAIOSFODNN7EXAMPLE";
    const SECRET_KEY: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn example(
        (method, path, query): (&str, &str, &str),
        headers: &[(&str, &str)],
        body: &'static str,
        signature: &str,
    ) -> Request {
        let digest = sha256(body.as_bytes());
        let mut headers: Vec<(String, String)> = headers
            .iter()
            .chain(&[
                ("host", "examplebucket.s3.amazonaws.com"),
                ("x-amz-content-sha256", digest.as_str()),
                ("x-amz-date", "20130524T000000Z"),
            ])
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect();
        headers.sort();
        let names: Vec<_> = headers.iter().map(|(name, _)| name.as_str()).collect();
        let signed = names.join(";");
        let authorization = format!(
            "{ALGORITHM} Credential={ACCESS_KEY}/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders={signed}, Signature={signature}"
        );
        headers.push(("authorization".into(), authorization));
        Request {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            version: "HTTP/1.1".into(),
            headers,
            body: body.into(),
        }
    }

    fn put() -> Request {
        example(
            ("PUT", "/test$file.text", ""),
            &[
                ("date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
            ],
            "Welcome to Amazon S3.",
            "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd",
        )
    }

    #[test]
    fn published_examples_are_accepted() {
        assert_eq!(sha256(b""), EMPTY);
        for request in [
            put(),
            example(
                ("GET", "/test.txt", ""),
                &[("range", "bytes=0-9")],
                "",
                "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41",
            ),
            example(
                ("GET", "/", "lifecycle"),
                &[],
                "",
                "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
            ),
            example(
                ("GET", "/", "prefix=J&max-keys=2"),
                &[],
                "",
                "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
            ),
        ] {
            assert!(verify(&request, ACCESS_KEY, SECRET_KEY), "{request:?}");
        }
    }

    #[test]
    fn every_change_after_signing_is_noticed() {
        let refused = |change: fn(&mut Request)| {
            let mut request = put();
            change(&mut request);
            !verify(&request, ACCESS_KEY, SECRET_KEY)
        };
        assert!(!refused(|_| ()));
        assert!(refused(|request| request.method = "POST".into()));
        assert!(refused(|request| request.path.push('x')));
        assert!(refused(|request| request.query = "acl".into()));
        assert!(refused(|request| request.body = "Welcome".into()));
        assert!(refused(|request| request.headers.clear()));
        assert!(refused(|request| {
            request.headers[0].1 = "Sat, 25 May 2013 00:00:00 GMT".into();
        }));
        // An access policy that the client did not sign.
        assert!(refused(|request| {
            let acl = ("x-amz-acl".into(), "public-read".into());
            request.headers.push(acl);
        }));
        assert!(!verify(&put(), "another", SECRET_KEY));
        assert!(!verify(&put(), ACCESS_KEY, "another"));
    }
}
