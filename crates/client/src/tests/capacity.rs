//! The limits of the download cache: what a finished run removes, and what it never does.
use super::{
    game::{file, File, Game},
    upstream::assets,
};
use crate::cache::Cache;
use sirius_asset_core::{log, region::Region, Error};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, UNITY_PROVIDER},
    log::Capture,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tracing::Level;

/// Files of the same size.
fn sounds<const N: usize>(names: [&str; N]) -> [File; N] {
    names.map(|name| file(name, CRI_PROVIDER, format!("@UTF{name}").as_bytes()))
}

/// The entry with the bytes of a file.
fn entry(game: &Game, file: &File) -> Option<PathBuf> {
    let entries = std::fs::read_dir(game.cache.path()).unwrap();
    entries
        .map(|entry| entry.unwrap().path())
        .find(|path| std::fs::read(path.join("data")).is_ok_and(|bytes| bytes == file.bytes))
}

fn held<const N: usize>(game: &Game, files: [&File; N]) -> [bool; N] {
    files.map(|file| entry(game, file).is_some())
}

fn metadata(game: &Game, file: &File) -> PathBuf {
    entry(game, file).unwrap().join("metadata.json")
}

fn last_use(game: &Game, file: &File) -> SystemTime {
    let metadata = std::fs::metadata(metadata(game, file)).unwrap();
    metadata.modified().unwrap()
}

/// Pretends that the last use of a file was that long ago.
fn age(game: &Game, file: &File, minutes: u64) -> SystemTime {
    let time = SystemTime::now() - Duration::from_secs(60 * minutes);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(metadata(game, file))
        .unwrap();
    file.set_modified(time).unwrap();
    file.metadata().unwrap().modified().unwrap()
}

fn limit(game: &mut Game, bytes: Option<u64>, entries: Option<usize>) {
    let assets = game.upstream.config.assets.as_mut().unwrap();
    (assets.cache_max_bytes, assets.cache_max_entries) = (bytes, entries);
}

/// Level, stage and the other fields of the events that a limit causes.
fn events(capture: &Capture) -> Vec<(Level, String)> {
    let events = capture.events().into_iter();
    let events = events.filter(|event| {
        let stage = event.fields.get("stage");
        stage.is_some_and(|stage| stage.starts_with("cache_") && stage != "cache_hit")
    });
    events
        .map(|event| {
            assert_eq!(event.target, log::UPDATE);
            let fields = event.fields.iter();
            let fields: Vec<_> = fields
                .map(|(name, text)| format!("{name}={text}"))
                .collect();
            (event.level, fields.join(" "))
        })
        .collect()
}

#[tokio::test]
async fn a_finished_run_removes_the_files_that_nobody_used_for_the_longest_time() {
    let mut game = Game::start(Region::Jp).await;
    let [a, b, c, d] = sounds(["a", "b", "c", "d"]);
    game.release("1", &[&a, &b, &c]);
    assert_eq!(game.requested().await.len(), 3);
    for (file, minutes) in [(&a, 30), (&b, 20), (&c, 10)] {
        age(&game, file, minutes);
    }
    limit(&mut game, None, Some(3));
    let capture = Capture::start();
    // Three files are within the limit, and this run uses one of them.
    game.release("2", &[&a]);
    assert!(game.requested().await.is_empty());
    assert_eq!(held(&game, [&a, &b, &c]), [true; 3]);
    assert_eq!(events(&capture), []);
    game.release("3", &[&d]);
    assert_eq!(game.requested().await, [d.name.as_str()]);
    assert_eq!(held(&game, [&a, &b, &c, &d]), [true, false, true, true]);

    let size = std::fs::metadata(metadata(&game, &a)).unwrap().len() + a.bytes.len() as u64;
    limit(&mut game, Some(2 * size), Some(3));
    assert!(game.requested().await.is_empty());
    assert_eq!(held(&game, [&a, &b, &c, &d]), [true, false, false, true]);
    limit(&mut game, Some(2 * size - 1), None);
    assert!(game.requested().await.is_empty());
    assert_eq!(held(&game, [&a, &b, &c, &d]), [false, false, false, true]);
    let removed = format!("bytes={size} completed=1 stage=cache_trimmed");
    assert_eq!(events(&capture), vec![(Level::INFO, removed); 3]);
}

#[tokio::test]
async fn the_files_of_the_run_stay_even_if_they_are_over_the_limits() {
    let mut game = Game::start(Region::Hk).await;
    let [a, b, c] = sounds(["a", "b", "c"]);
    let other = file("other", UNITY_PROVIDER, b"UnityFS\0other");
    limit(&mut game, Some(1), Some(1));
    let capture = Capture::start();
    game.release("1.0.0.1", &[&a, &b, &c]);
    assert_eq!(game.requested().await.len(), 3);
    assert_eq!(held(&game, [&a, &b, &c]), [true; 3]);
    // The oldest file of all is part of this run too, so the limits cost no request.
    age(&game, &b, 1_000_000);
    assert!(game.requested().await.is_empty());
    assert_eq!(held(&game, [&a, &b, &c]), [true; 3]);

    game.release("1.0.0.2", &[&other, &b]);
    assert_eq!(game.requested().await, [other.name.as_str()]);
    assert_eq!(
        held(&game, [&a, &b, &c, &other]),
        [false, true, false, true]
    );
    // Any other plan misses, because nothing else fits.
    game.release("1.0.0.3", &[&a]);
    assert_eq!(game.requested().await, [a.name.as_str()]);
    assert_eq!(game.cached(), 1);
    let stages: Vec<_> = events(&capture)
        .into_iter()
        .map(|(level, fields)| {
            let (_, stage) = fields.split_once("stage=").unwrap();
            format!("{level} {stage}")
        })
        .collect();
    let (over, trimmed) = ("WARN cache_over_limit total", "INFO cache_trimmed");
    let expected = [
        format!("{over}=3"),
        format!("{over}=3"),
        trimmed.into(),
        format!("{over}=2"),
        trimmed.into(),
        format!("{over}=1"),
    ];
    assert_eq!(stages, expected);
}

#[tokio::test]
async fn a_run_that_fails_removes_nothing() {
    let mut game = Game::start(Region::Jp).await;
    let [a, b, c] = sounds(["a", "b", "c"]);
    limit(&mut game, None, Some(1));
    game.release("1", &[&a]);
    assert_eq!(game.requested().await.len(), 1);
    game.release("2", &[&b, &c]);
    game.upstream.cdn.answer(&c.name, 404, "");
    let (result, _) = game.run(&game.upstream.client()).await;
    assert!(matches!(result, Err(Error::Status(404))));
    assert_eq!(held(&game, [&a, &b, &c]), [true, true, false]);
    // The game releases another version while the last file arrives.
    game.release("3", &[&c]);
    let api = game.upstream.api.clone();
    let update = move || api.update(|snapshot| snapshot.resource_version = "4".into());
    game.upstream.cdn.on_request(&c.name, update);
    let (result, files) = game.run(&game.upstream.client()).await;
    assert!(matches!(result, Err(Error::Snapshot)));
    assert_eq!(files, [c.name.as_str()]);
    assert_eq!(held(&game, [&a, &b, &c]), [true; 3]);

    game.release("5", &[&c]);
    assert!(game.requested().await.is_empty());
    assert_eq!(held(&game, [&a, &b, &c]), [false, false, true]);
}

#[tokio::test]
async fn without_a_limit_a_run_changes_nothing_about_old_files() {
    let mut game = Game::start(Region::Jp).await;
    let [a, b] = sounds(["a", "b"]);
    let capture = Capture::start();
    game.release("1", &[&a, &b]);
    assert_eq!(game.requested().await.len(), 2);
    let old = age(&game, &a, 1_000_000);
    for version in ["2", "3"] {
        game.release(version, &[&a]);
        assert!(game.requested().await.is_empty());
        assert_eq!(last_use(&game, &a), old);
    }
    assert_eq!(held(&game, [&a, &b]), [true; 2]);
    // A limit that is never reached is enough to record a hit.
    let start = SystemTime::now();
    limit(&mut game, Some(u64::MAX), None);
    assert!(game.requested().await.is_empty());
    assert!(last_use(&game, &a) >= start);
    assert_eq!(held(&game, [&a, &b]), [true; 2]);
    assert_eq!(events(&capture), []);
}

/// Unix can delete the open lock file along with the directory.
#[cfg(unix)]
#[tokio::test]
async fn a_problem_with_old_files_does_not_undo_the_download() {
    let mut game = Game::start(Region::Hk).await;
    let [a] = sounds(["a"]);
    limit(&mut game, None, Some(1));
    game.release("1.0.0.1", &[&a]);
    // The last request of a Global download repeats the one for the hash of the catalog.
    let (cdn, cache) = (game.upstream.cdn.clone(), game.cache.path().to_path_buf());
    game.upstream.cdn.on_request(&a.name, move || {
        cdn.on_request("catalog_1.0.0.1.hash", move || {
            std::fs::remove_dir_all(cache).unwrap()
        })
    });
    let capture = Capture::start();
    let (result, files) = game.run(&game.upstream.client()).await;
    assert_eq!(result.unwrap().update.unwrap().assets.len(), 1);
    assert_eq!(files, [a.name.as_str()]);
    let failed = "error_code=io_failed stage=cache_trim_failed";
    assert_eq!(events(&capture), [(Level::WARN, failed.into())]);
    assert_eq!(game.requested().await, [a.name.as_str()]);
}

#[test]
fn a_dropped_run_removes_no_more_files_and_keeps_the_lock_until_then() {
    let cache = tempfile::tempdir().unwrap();
    let names = ["a", "b"].map(|digit| digit.repeat(64));
    for name in &names {
        std::fs::create_dir(cache.path().join(name)).unwrap();
    }
    let mut config = assets(None);
    config.cache_directory = Some(cache.path().into());
    config.cache_max_entries = Some(1);
    let open = || Cache::open(&config).map(Option::unwrap);
    let left = |root: &Path| names.iter().filter(|name| root.join(name).exists()).count();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        // The only thread for blocking work is busy when the run is dropped.
        let (release, busy) = std::sync::mpsc::channel::<()>();
        tokio::task::spawn_blocking(move || busy.recv());
        {
            let trim = open().unwrap().trim();
            tokio::pin!(trim);
            tokio::select! {
                biased;
                () = &mut trim => panic!("nothing could be removed yet"),
                () = std::future::ready(()) => {}
            }
        }
        assert!(matches!(open(), Err(Error::Busy)));
        drop(release);
        tokio::task::spawn_blocking(|| ()).await.unwrap();
        assert_eq!(left(cache.path()), 2);
        open().unwrap().trim().await;
        assert_eq!(left(cache.path()), 1);
        assert!(open().is_ok());
    });
}
