//! Which places of stable trees overlap, and what an operator reads about it.
use super::{stable_export::stable, *};

/// A stable tree below `directory`, from a provider called `name`.
fn tree(name: &str, directory: impl Into<PathBuf>, prefix: &str) -> Provider {
    Provider {
        name: name.into(),
        prefix: prefix.into(),
        ..stable(local(directory.into()), true)
    }
}
fn bucket(name: &str, endpoint: &str, bucket: &str, prefix: &str) -> Provider {
    let backend = format!("{{type: s3, endpoint: '{endpoint}', bucket: {bucket}, region: any}}");
    Provider {
        backend: yaml_serde::from_str(&backend).unwrap(),
        ..tree(name, "unused", prefix)
    }
}
/// What is wrong with a configuration of these two, if anything.
fn conflict(first: Provider, second: Provider) -> Option<String> {
    let mut both = config(first);
    both.providers.push(second);
    match both.stable_targets(Region::Jp) {
        Ok(targets) => {
            assert_eq!(targets.len(), 2);
            None
        }
        Err(error) => {
            assert_eq!(error.code(), "storage_target_overlap");
            Some(error.to_string())
        }
    }
}

#[test]
fn equal_and_nested_trees_are_named_in_the_error() {
    let directory = Path::new("/synthetic/published");
    let one = |prefix| tree("one", directory, prefix);
    let two = |prefix| tree("two", directory, prefix);
    for (first, second, text) in [
        (
            one("a"),
            two("a"),
            r#"provider "two" (prefix "a") has the same place as provider "one" (prefix "a")"#,
        ),
        (
            one("a"),
            two("a/b"),
            r#"provider "two" (prefix "a/b") lies inside provider "one" (prefix "a")"#,
        ),
        (
            one("a/b/c"),
            two("a"),
            r#"provider "two" (prefix "a") contains provider "one" (prefix "a/b/c")"#,
        ),
        // The same directory in other words.
        (
            one("a/b"),
            tree("two", directory.join("a"), "b"),
            r#"provider "two" (prefix "b") has the same place as provider "one" (prefix "a/b")"#,
        ),
        (
            one("{region}"),
            two("jp"),
            r#"provider "two" (prefix "jp") has the same place as provider "one" (prefix "jp")"#,
        ),
    ] {
        let expected = format!("stable storage targets overlap: {text}");
        assert_eq!(conflict(first, second).unwrap(), expected);
    }
    for (first, second) in [
        ("a", "ab"),
        ("a/b", "a/c"),
        ("a/b", "b"),
        ("jp", "{region}2"),
    ] {
        assert_eq!(conflict(one(first), two(second)), None, "{first} {second}");
    }
}

#[test]
fn buckets_are_compared_by_endpoint_name_and_prefix() {
    let one = || bucket("one", "https://s3.example", "assets", "a");
    for same in ["https://s3.example/", "https://S3.example:443"] {
        assert!(conflict(one(), bucket("two", same, "assets", "a")).is_some());
        let text = conflict(one(), bucket("two", same, "assets", "a/b")).unwrap();
        assert!(
            !text.contains("s3.example") && !text.contains("assets"),
            "{text}"
        );
    }
    let mut virtual_host = bucket("two", "https://s3.example", "assets", "a");
    if let Backend::S3 { path_style, .. } = &mut virtual_host.backend {
        *path_style = false;
    }
    assert!(conflict(one(), virtual_host).is_some());
    for other in [
        bucket("two", "https://s3.example:8443", "assets", "a"),
        bucket("two", "https://other.example", "assets", "a"),
        bucket("two", "https://s3.example", "more-assets", "a"),
        bucket("two", "https://s3.example", "assets", "b"),
        tree("two", "a", "a"),
    ] {
        assert_eq!(conflict(one(), other), None);
    }
}

#[test]
fn directories_are_compared_as_places_and_not_as_text() {
    let root = tempfile::tempdir().unwrap();
    let (real, sibling) = (root.path().join("real"), root.path().join("sibling"));
    for directory in [&real, &sibling] {
        std::fs::create_dir(directory).unwrap();
    }
    let here = std::env::current_dir().unwrap();
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut same = vec![
        (here.join("not-created"), "not-created".into()),
        (here.join("not-created"), "./not-created/".into()),
        (real.clone(), sibling.join("../real")),
        (real.clone(), root.path().join("absent/../real")),
    ];
    #[cfg(unix)]
    {
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        same.push((real.clone(), link.clone()));
        same.push((real.join("deeper/still"), link.join("deeper/still")));
    }
    for (first, second) in same {
        let text = conflict(tree("one", &first, "a"), tree("two", &second, "a")).unwrap();
        assert!(
            !text.contains("real") && !text.contains("not-created"),
            "{text}"
        );
        assert!(conflict(tree("one", &first, "a"), tree("two", &second, "a/b")).is_some());
        assert!(conflict(tree("one", &first, "a"), tree("two", &second, "b")).is_none());
    }
    // A link in the place of a prefix leads two regions to one tree.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(real.join("jp"), real.join("hk")).unwrap();
        std::fs::create_dir(real.join("jp")).unwrap();
        assert!(conflict(tree("one", &real, "jp"), tree("two", &real, "hk")).is_some());
    }
    assert!(!here.join("not-created").exists());
}

#[test]
fn one_fixed_prefix_is_right_for_one_region_and_wrong_for_two() {
    let place = |provider: &Provider, region| {
        let mut targets = config(provider.clone()).stable_targets(region).unwrap();
        targets.remove(0)
    };
    let fixed = tree("files", "/synthetic/published", "hk");
    let (jp, hk) = (place(&fixed, Region::Jp), place(&fixed, Region::Hk));
    assert_eq!(jp.overlap(&hk), Some("has the same place as"));
    let templated = tree("files", "/synthetic/published", "{region}");
    let (jp, hk) = (place(&templated, Region::Jp), place(&templated, Region::Hk));
    assert_eq!(jp.overlap(&hk), None);
    assert!(matches!(
        config(templated).stable_targets(Region::Cn),
        Err(Error::ReservedRegion)
    ));
}

/// The rule is for whoever publishes. A configuration can be right for one region and wrong for another, and
/// a preview says where the objects would go, whatever is there.
#[tokio::test]
async fn overlapping_trees_can_be_previewed_but_not_published() {
    let root = tempfile::tempdir().unwrap();
    let source = fixture();
    let published = root.path().join("published");
    let mut both = config(tree("one", &published, "a"));
    both.providers.push(tree("two", &published, "a/b"));
    both.validate().unwrap();
    assert_eq!(both.plan(Region::Jp).unwrap().providers.len(), 2);
    let publish = |config: Config| {
        let source = source.path().to_owned();
        async move {
            let (_tx, rx) = watch::channel(false);
            config.publish(&source, Region::Jp, rx).await
        }
    };
    assert!(matches!(
        publish(both.clone()).await,
        Err(Error::TargetOverlap(_))
    ));
    assert!(!published.exists());

    // Versioned trees have names of their own, also below a stable one.
    both.providers[1].layout = Layout::Publication;
    assert_eq!(both.stable_targets(Region::Jp).unwrap().len(), 1);
    publish(both).await.unwrap();
}
