//! Files that the catalog names and the CDN does not have, and the refusals that mean something else.
use super::game::{file, File, Game};
use crate::Progress;
use sirius_asset_catalog::{MissingAsset, Receipt, UpdateReceipt};
use sirius_asset_core::{log, region::Region, Error};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    log::Capture,
};
use std::path::Path;
use tokio::sync::watch;
use tracing::Level;

/// Four files that a plan has in this order.
fn files() -> [File; 4] {
    ["a", "b", "c", "d"].map(|name| file(name, CRI_PROVIDER, format!("@UTF{name}").as_bytes()))
}

/// A published version with these files, and a client that takes one file after the other.
async fn game(region: Region, files: &[&File], max_missing_files: usize) -> Game {
    let mut game = Game::start(region).await;
    let assets = game.upstream.config.assets.as_mut().unwrap();
    assets.max_missing_files = max_missing_files;
    assets.concurrency = 1;
    game.release("1.0.0.1", files);
    game
}

fn refuse(game: &Game, file: &File, status: u16) {
    game.upstream.cdn.answer(&file.name, status, "");
}

/// Changes the answer for a file as soon as the first request for it has one.
fn then(game: &Game, file: &File, status: u16) {
    let (cdn, name, bytes) = (
        game.upstream.cdn.clone(),
        file.name.clone(),
        file.bytes.clone(),
    );
    let answer = move || cdn.answer(&name, status, bytes);
    game.upstream.cdn.on_request(&file.name, answer);
}

fn names(files: &[&File]) -> Vec<String> {
    files.iter().map(|file| file.name.clone()).collect()
}

async fn run(game: &Game) -> (Result<Receipt, Error>, Vec<String>) {
    game.run(&game.upstream.client()).await
}

fn missing(update: &UpdateReceipt) -> Vec<(&str, u16)> {
    let missing = update.missing.iter();
    missing
        .map(|file| (file.relative_path.as_str(), file.http_status))
        .collect()
}

fn outputs(game: &Game) -> usize {
    std::fs::read_dir(game.output.path()).unwrap().count()
}

/// Whether a finished run has this file.
fn published(game: &Game, file: &File) -> bool {
    let mut paths = super::files(game.output.path()).into_keys();
    paths.any(|path| path.ends_with(Path::new("assets").join(&file.name)))
}

/// Level and fields of the events about missing files.
fn events(capture: &Capture) -> Vec<(Level, String)> {
    let events = capture.events().into_iter().filter(|event| {
        let stage = event.fields.get("stage");
        stage.is_some_and(|stage| stage.starts_with("missing_files"))
    });
    events
        .map(|event| {
            assert_eq!(event.target, log::UPDATE);
            let fields: Vec<_> = event
                .fields
                .iter()
                .map(|(name, text)| format!("{name}={text}"))
                .collect();
            (event.level, fields.join(" "))
        })
        .collect()
}

#[tokio::test]
async fn a_run_finishes_without_a_file_that_the_cdn_does_not_have() {
    for (region, status) in [(Region::Jp, 403), (Region::Hk, 404)] {
        let [a, b, c, d] = files();
        let game = game(region, &[&a, &b, &c, &d], 1).await;
        refuse(&game, &b, status);
        let capture = Capture::start();
        let mut client = game.upstream.client();
        let (sender, progress) = watch::channel(Progress::default());
        client.set_download_progress(sender);
        let (result, requested) = game.run(&client).await;
        // Once more after all others, and then the first of three witnesses settles it.
        assert_eq!(requested, names(&[&a, &b, &c, &d, &b, &a]));
        let receipt = result.unwrap();
        let update = receipt.update.unwrap();
        assert_eq!(missing(&update), [(b.name.as_str(), status)]);
        assert_eq!((update.assets.len(), update.total_bytes), (3, 15));
        let Progress {
            completed,
            missing,
            total,
            bytes,
            ..
        } = *progress.borrow();
        assert_eq!((completed, missing, total, bytes), (3, 1, Some(4), 15));
        let expected = format!("failed=1 stage=missing_files status={status} total=4");
        assert_eq!(events(&capture), [(Level::WARN, expected)]);
        assert_eq!((outputs(&game), game.cached()), (1, 3));
    }
}

#[tokio::test]
async fn by_default_the_first_refusal_ends_the_run() {
    let [a, b, c, d] = files();
    let game = game(Region::Jp, &[&a, &b, &c, &d], 0).await;
    refuse(&game, &b, 404);
    let capture = Capture::start();
    let (result, requested) = run(&game).await;
    assert!(matches!(result, Err(Error::Status(404))));
    assert_eq!(requested, names(&[&a, &b]));
    assert_eq!(events(&capture), []);
    assert_eq!(outputs(&game), 0);
}

#[tokio::test]
async fn a_file_that_arrives_at_the_second_request_is_not_missing() {
    let [a, b, c, d] = files();
    let game = game(Region::Jp, &[&a, &b, &c, &d], 1).await;
    refuse(&game, &b, 404);
    then(&game, &b, 200);
    let (result, requested) = run(&game).await;
    assert_eq!(requested, names(&[&a, &b, &c, &d, &b]));
    let update = result.unwrap().update.unwrap();
    assert_eq!((update.assets.len(), update.missing.len()), (4, 0));
    let receipt = sonic_rs::to_string(&update).unwrap();
    assert!(!receipt.contains("missing"), "{receipt}");
}

/// Wrong credentials refuse every file, and a file that is missing beside them changes nothing.
#[tokio::test]
async fn refusals_of_all_files_are_no_missing_files() {
    for (limit, requests) in [(1, 2), (3, 4), (4, 8), (100, 8)] {
        let all = files();
        let all = all.each_ref();
        let game = game(Region::Jp, &all, limit).await;
        for file in all {
            refuse(&game, file, 403);
        }
        let capture = Capture::start();
        let (result, requested) = run(&game).await;
        assert!(matches!(result, Err(Error::Status(403))));
        assert_eq!(requested.len(), requests, "limit {limit}");
        let expected = "failed=4 stage=missing_files_unconfirmed status=403 total=4";
        let expected = (limit >= 4).then(|| (Level::WARN, expected.to_owned()));
        assert_eq!(events(&capture), Vec::from_iter(expected));
        assert_eq!(outputs(&game), 0);
    }
}

#[tokio::test]
async fn credentials_that_end_within_a_run_are_noticed() {
    let [a, b, c, d] = files();
    let all = [&a, &b, &c, &d];
    let game = game(Region::Jp, &all, 2).await;
    // The CDN serves the first two files and from then on nothing.
    let cdn = game.upstream.cdn.clone();
    let refused = names(&all);
    game.upstream.cdn.on_request(&b.name, move || {
        for name in &refused {
            cdn.answer(name, 403, "");
        }
    });
    let (result, requested) = run(&game).await;
    assert!(matches!(result, Err(Error::Status(403))));
    // The witnesses are what the CDN sent before.
    assert_eq!(requested, names(&[&a, &b, &c, &d, &c, &d, &a, &b]));
    assert_eq!(outputs(&game), 0);
}

#[tokio::test]
async fn any_of_three_witnesses_is_enough() {
    let [a, b, c, d] = files();
    let e = file("e", CRI_PROVIDER, b"@UTFe");
    let f = file("f", CRI_PROVIDER, b"@UTFf");
    let game = game(Region::Jp, &[&a, &b, &c, &d, &e, &f], 1).await;
    refuse(&game, &b, 404);
    // Those between the first, the middle and the last do not matter.
    then(&game, &a, 403);
    then(&game, &d, 503);
    let (result, requested) = run(&game).await;
    assert_eq!(requested, names(&[&a, &b, &c, &d, &e, &f, &b, &a, &d, &f]));
    assert_eq!(missing(&result.unwrap().update.unwrap()).len(), 1);
}

/// This is what a repeated run looks like: the cache has all files but the missing one.
#[tokio::test]
async fn files_from_the_cache_are_witnesses_if_the_cdn_sent_nothing_else() {
    let [a, b, c, d] = files();
    let game = game(Region::Jp, &[&a, &b, &c, &d], 1).await;
    refuse(&game, &c, 404);
    assert!(run(&game).await.0.is_ok());
    let (result, requested) = run(&game).await;
    assert_eq!(requested, names(&[&c, &c, &a]));
    let update = result.unwrap().update.unwrap();
    assert_eq!((update.cache_hits, missing(&update).len()), (3, 1));

    // The entries of the cache prove nothing by themselves.
    for file in [&a, &b, &d] {
        refuse(&game, file, 403);
    }
    let (result, requested) = run(&game).await;
    assert!(matches!(result, Err(Error::Status(404))));
    assert_eq!(requested, names(&[&c, &c, &a, &b, &d]));

    // Nothing remembers that the file was missing.
    for file in [&a, &b, &c, &d] {
        game.upstream.cdn.put(&file.name, file.bytes.clone());
    }
    let (result, requested) = run(&game).await;
    assert_eq!(requested, names(&[&c]));
    assert!(result.unwrap().update.unwrap().missing.is_empty());
}

/// The cache has the file, but only with a key that is no longer in use.
#[tokio::test]
async fn an_unusable_cache_entry_does_not_replace_a_missing_file() {
    let plain = file("plain", CRI_PROVIDER, b"@UTFplain");
    let chat = file("chat", CRYPT_PROVIDER, b"UnityFS\0chat");
    let mut old_key = chat.clone();
    old_key.bytes.iter_mut().for_each(|byte| *byte ^= 0x55);
    let mut game = game(Region::Jp, &[&old_key, &plain], 1).await;
    let decrypt = game.upstream.config.assets.as_mut().unwrap().decrypt.take();
    assert!(run(&game).await.0.is_ok());
    assert!(published(&game, &chat));

    game.upstream.config.assets.as_mut().unwrap().decrypt = decrypt;
    refuse(&game, &chat, 404);
    for directory in std::fs::read_dir(game.output.path()).unwrap() {
        std::fs::remove_dir_all(directory.unwrap().path()).unwrap();
    }
    let (result, _) = run(&game).await;
    assert_eq!(missing(&result.unwrap().update.unwrap()).len(), 1);
    assert!(published(&game, &plain) && !published(&game, &chat));
}

#[tokio::test]
async fn more_missing_files_than_the_limit_end_the_run_at_once() {
    let [a, b, c, d] = files();
    let game = game(Region::Hk, &[&a, &b, &c, &d], 1).await;
    refuse(&game, &b, 404);
    refuse(&game, &c, 403);
    let (result, requested) = run(&game).await;
    assert!(matches!(result, Err(Error::Status(403))));
    assert_eq!(requested, names(&[&a, &b, &c]));
    assert_eq!(outputs(&game), 0);
}

#[tokio::test]
async fn other_failures_are_no_missing_files() {
    for status in [401, 410, 500, 503] {
        for second in [false, true] {
            let [a, b, c, d] = files();
            let game = game(Region::Jp, &[&a, &b, &c, &d], 4).await;
            refuse(&game, &b, if second { 404 } else { status });
            if second {
                then(&game, &b, status);
            }
            let attempts = match status {
                500 | 503 => game.upstream.config.network.asset_retry.attempts,
                _ => 1,
            };
            let (result, requested) = run(&game).await;
            assert!(matches!(result, Err(Error::Status(answer)) if answer == status));
            let mut expected = names(&if second {
                vec![&a, &b, &c, &d]
            } else {
                vec![&a]
            });
            expected.extend(vec![b.name.clone(); attempts]);
            assert_eq!(requested, expected, "status {status}");
            assert_eq!(outputs(&game), 0);
        }
    }
}

/// A damaged file is there. It fails the run even while others may be missing.
#[tokio::test]
async fn a_file_with_wrong_content_is_not_missing() {
    let plain = file("a", UNITY_PROVIDER, b"UnityFS\0plain");
    let [_, b, c, _] = files();
    let game = game(Region::Jp, &[&plain, &b, &c], 3).await;
    game.upstream.cdn.put(&plain.name, "<html></html>");
    let (result, _) = run(&game).await;
    assert!(result.is_err());
    assert_eq!(outputs(&game), 0);
}

#[tokio::test]
async fn a_new_version_during_the_run_still_ends_it() {
    let [a, b, c, d] = files();
    let game = game(Region::Jp, &[&a, &b, &c, &d], 1).await;
    refuse(&game, &d, 404);
    let api = game.upstream.api.clone();
    let update = move || api.update(|snapshot| snapshot.resource_version = "1.0.0.2".into());
    game.upstream.cdn.on_request(&d.name, update);
    let (result, _) = run(&game).await;
    assert!(result.is_err());
    assert_eq!(outputs(&game), 0);
}

/// Parallel requests make no difference: the files of a batch are judged together.
#[tokio::test]
async fn the_order_of_the_list_is_the_order_of_the_plan() {
    let files = files();
    let all = files.each_ref();
    let mut game = game(Region::Jp, &all, 2).await;
    game.upstream.config.assets.as_mut().unwrap().concurrency = 4;
    refuse(&game, all[3], 404);
    refuse(&game, all[0], 403);
    let (result, _) = run(&game).await;
    let update = result.unwrap().update.unwrap();
    let expected = [(all[0].name.as_str(), 403), (all[3].name.as_str(), 404)];
    assert_eq!(missing(&update), expected);
    let first: &MissingAsset = &update.missing[0];
    let text = format!(
        r#"{{"relative_path":"{}","provider":"cri","http_status":403}}"#,
        all[0].name
    );
    assert_eq!(sonic_rs::to_string(first).unwrap(), text);
}
