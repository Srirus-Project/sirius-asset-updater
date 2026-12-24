//! The requests that one object takes, and what the answers of the store lead to.
use super::*;
use crate::{backend::storage_error, remote_check::remote_size, upload::WRITE_CHUNK};
use sirius_asset_testkit::s3::Operation::{self, *};

const KEY: &str = "hk/object.json";
const NAME: &str = "/synthetic-bucket/hk/object.json";

const SMALL: &[Operation] = &[Write, Stat, Read];
const LARGE: &[Operation] = &[
    StartUpload,
    WritePart,
    WritePart,
    CompleteUpload,
    Stat,
    Read,
];

/// Writes one object in at most two attempts and returns the requests as well. The parts in which an
/// object is read back count as one request.
async fn write(
    server: &fake_s3::Server,
    key: &str,
    body: &[u8],
) -> (Result<(), Error>, Vec<Operation>) {
    let op = server.config.providers[0].backend.reader().unwrap();
    let earlier = server.s3.operations().len();
    let (_tx, mut stop) = watch::channel(false);
    let result = publisher(&server.config)
        .write_small(&op, key, body.to_vec(), &mut stop)
        .await;
    let mut operations = server.s3.operations().split_off(earlier);
    operations.dedup_by(|next, last| *next == Read && *last == Read);
    (result, operations)
}

fn refuse(server: &fake_s3::Server, operation: Operation, status: u16, code: &'static str) {
    server.s3.set_fault(Fault::FirstRefused {
        operation,
        status,
        code,
    });
}

#[tokio::test]
async fn a_temporary_failure_of_any_request_repeats_the_object() {
    let server = server().await;
    let large = vec![0x5a; WRITE_CHUNK + 1];
    // Which request fails, and all requests of that attempt.
    for (body, complete, refused, attempt) in [
        (&b"{}"[..], SMALL, Write, &SMALL[..1]),
        (b"{}", SMALL, Stat, &SMALL[..2]),
        (b"{}", SMALL, Read, SMALL),
        (&large, LARGE, StartUpload, &LARGE[..1]),
        (
            &large,
            LARGE,
            WritePart,
            &[StartUpload, WritePart, AbortUpload],
        ),
        (
            &large,
            LARGE,
            CompleteUpload,
            &[
                StartUpload,
                WritePart,
                WritePart,
                CompleteUpload,
                AbortUpload,
            ],
        ),
        (&large, LARGE, Stat, &LARGE[..5]),
        (&large, LARGE, Read, LARGE),
    ] {
        refuse(&server, refused, 503, "ServiceUnavailable");
        let (result, operations) = write(&server, KEY, body).await;
        assert!(result.is_ok(), "{refused:?}");
        assert_eq!(operations, [attempt, complete].concat(), "{refused:?}");
        assert_eq!(server.s3.object(NAME).unwrap(), body);

        refuse(&server, refused, 403, "AccessDenied");
        let (result, operations) = write(&server, KEY, body).await;
        assert!(matches!(result, Err(Error::Storage)), "{refused:?}");
        assert_eq!(operations, attempt, "{refused:?}");
    }
    // The answer to this request may begin before the store knows that it has failed.
    for (code, attempts) in [("InternalError", 2), ("AccessDenied", 1)] {
        refuse(&server, CompleteUpload, 200, code);
        let (result, operations) = write(&server, KEY, &large).await;
        assert_eq!(result.is_ok(), attempts == 2, "{code}");
        let started = operations.iter().filter(|o| **o == StartUpload).count();
        assert_eq!(started, attempts, "{code}");
    }
    assert_eq!(server.s3.rejected(), 0);
}

#[tokio::test]
async fn status_and_code_decide_whether_a_failure_is_temporary() {
    let server = server().await;
    for (status, code, temporary) in [
        (429, "", true),
        (500, "", true),
        (502, "", true),
        (503, "", true),
        (504, "", true),
        (400, "RequestTimeout", true),
        (403, "SlowDown", true),
        (409, "OperationAborted", true),
        (409, "InvalidBucketState", true),
        (409, "", true),
        (400, "", false),
        (401, "", false),
        (404, "NoSuchBucket", false),
        (412, "PreconditionFailed", false),
        (501, "NotImplemented", false),
    ] {
        refuse(&server, Write, status, code);
        let (result, operations) = write(&server, KEY, b"{}").await;
        if temporary {
            assert!(result.is_ok(), "{status} {code}");
            assert_eq!(operations, [&[Write], SMALL].concat(), "{status} {code}");
        } else {
            assert!(matches!(result, Err(Error::Storage)), "{status} {code}");
            assert_eq!(operations, [Write], "{status} {code}");
        }
    }
}

#[tokio::test]
async fn an_absent_object_differs_from_one_that_cannot_be_examined() {
    let server = server().await;
    let op = server.config.providers[0].backend.reader().unwrap();
    assert_eq!(remote_size(&op, KEY).await.unwrap(), None);
    server.s3.put(NAME, "content");
    assert_eq!(remote_size(&op, KEY).await.unwrap(), Some(7));
    for (status, temporary) in [(403, false), (429, true), (503, true)] {
        refuse(&server, Stat, status, "");
        let error = remote_size(&op, KEY).await.unwrap_err();
        assert_eq!(matches!(error, Error::Transport), temporary, "{status}");
        assert_eq!(matches!(error, Error::Storage), !temporary, "{status}");
    }
    assert_eq!(server.s3.operations(), [Stat; 5]);
    // Without a length there is nothing to compare, and the object does not count as stored.
    server.s3.set_fault(Fault::LengthsUnknown);
    let (result, operations) = write(&server, KEY, b"{}").await;
    assert!(matches!(result, Err(Error::Verification)));
    assert_eq!(operations, [Write, Stat]);
}

#[tokio::test]
async fn one_request_deletes_one_object_whether_it_exists_or_not() {
    let server = server().await;
    let op = server.config.providers[0].backend.reader().unwrap();
    server.s3.put(NAME, "content");
    let delete = async || op.delete(KEY).await.map_err(storage_error);
    delete().await.unwrap();
    assert!(server.s3.names().is_empty());
    delete().await.unwrap();
    // Some stores say that there was nothing to delete.
    refuse(&server, Delete, 404, "NoSuchKey");
    delete().await.unwrap();
    refuse(&server, Delete, 403, "AccessDenied");
    assert!(matches!(delete().await, Err(Error::Storage)));
    refuse(&server, Delete, 503, "SlowDown");
    assert!(matches!(delete().await, Err(Error::Transport)));
    assert_eq!(server.s3.operations(), [Delete; 5]);
    assert_eq!(server.s3.rejected(), 0);
}

#[tokio::test]
async fn keys_with_any_character_are_signed_as_the_store_reads_them() {
    let server = server().await;
    let large = vec![0x5a; WRITE_CHUNK + 1];
    for (key, name) in [
        ("hk/a b.json", "hk/a%20b.json"),
        ("hk/(1)'!*~$.json", "hk/(1)'!*~%24.json"),
        ("hk/夢+&=?#%.json", "hk/%E5%A4%A2%2B%26%3D%3F%23%25.json"),
    ] {
        for body in [b"{}", &large[..]] {
            write(&server, key, body).await.0.unwrap();
            let stored = server.s3.object(&format!("/synthetic-bucket/{name}"));
            assert_eq!(stored.unwrap(), body, "{key}");
        }
    }
    assert_eq!(server.s3.names().len(), 3);
    assert_eq!(server.s3.rejected(), 0);
}

/// AWS opens a session for buckets with such a name. Other stores know nothing of it.
#[tokio::test]
async fn the_name_of_a_directory_bucket_means_nothing_outside_aws() {
    let mut server = server().await;
    if let Backend::S3 { bucket, .. } = &mut server.config.providers[0].backend {
        *bucket = "synthetic--usw2-az1--x-s3".into();
    }
    let (result, operations) = write(&server, KEY, b"{}").await;
    result.unwrap();
    assert_eq!(operations, SMALL);
    let sessions = |query: &str| query.contains("session");
    assert!(!server.s3.requests().iter().any(|r| sessions(&r.query)));
}
