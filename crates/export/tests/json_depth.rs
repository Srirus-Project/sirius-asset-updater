//! JSON that nests too deep is an error, never the end of the process. The fields of a Unity object
//! are read back after they are written, so everything unity-rs can read has to stay below the
//! limit of the JSON parser.
use serde::Deserialize;

/// Far more than any limit, and more than a stack holds.
const TOO_DEEP: usize = 10_000;

fn nested((open, close): (&str, &str), levels: usize) -> String {
    [&open.repeat(levels), "null", &close.repeat(levels)].concat()
}
const ARRAY: (&str, &str) = ("[", "]");
const OBJECT: (&str, &str) = (r#"{"a":"#, "}");

/// Runs `test` on a stack that also has room for the large frames of an unoptimized build.
fn on_a_large_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(64 * 1024 * 1024);
    thread.spawn(test).unwrap().join().unwrap();
}

#[derive(Deserialize, Debug)]
struct Fields {
    #[serde(default)]
    a: Option<Box<Fields>>,
}

#[test]
fn values_and_typed_fields_that_nest_too_deep_are_errors() {
    on_a_large_stack(|| {
        for kind in [ARRAY, OBJECT] {
            let json = nested(kind, TOO_DEEP);
            let error = sonic_rs::from_str::<sonic_rs::Value>(&json).unwrap_err();
            assert!(error.to_string().contains("nesting of JSON"), "{error}");
            assert!(sonic_rs::from_slice::<sonic_rs::Value>(json.as_bytes()).is_err());
        }
        let error = sonic_rs::from_str::<Fields>(&nested(OBJECT, TOO_DEEP)).unwrap_err();
        assert!(error.to_string().contains("nesting of JSON"), "{error}");
        let fields = sonic_rs::from_str::<Fields>(&nested(OBJECT, 100)).unwrap();
        let depth = std::iter::successors(Some(&fields), |fields| fields.a.as_deref()).count();
        assert_eq!(depth, 100);
    });
}

#[test]
fn fields_that_nobody_asks_for_are_skipped_at_any_depth() {
    #[derive(Deserialize)]
    struct Known {
        known: u8,
    }
    for kind in [ARRAY, OBJECT] {
        let json = format!(r#"{{"unknown":{},"known":7}}"#, nested(kind, TOO_DEEP));
        assert_eq!(sonic_rs::from_str::<Known>(&json).unwrap().known, 7);
        let cut_off = &json[..json.len() - 20];
        assert!(sonic_rs::from_str::<Known>(cut_off).is_err());
    }
}

#[cfg(unix)]
mod unity {
    use sirius_asset_export::{ExportConfig, ExportRuntime};
    use sirius_asset_journal::summary::ExportSummary;
    use sirius_asset_testkit::{
        catalog::CRYPT_PROVIDER,
        child,
        env::Variable,
        publication, script,
        unity::described::{synthetic_described_objects, Described, Value},
    };
    use std::path::Path;

    /// The limit of unity-rs for values within values.
    const DEEPEST: usize = 128;

    /// An object of a class without a decoder, with a number `levels` below the object.
    fn bundle(levels: usize) -> Vec<u8> {
        let innermost = Value::Int(42);
        let nested = |value, _| Value::Struct(vec![("a", value)]);
        synthetic_described_objects(&[Described {
            class: 12345,
            path_id: 5,
            fields: vec![("a", (1..levels).fold(innermost, nested))],
        }])
    }

    async fn export(root: &Path, bundle: &[u8]) -> ExportSummary {
        let input = publication::complete(root, &[("deep.bundle", CRYPT_PROVIDER, bundle)]);
        script::write(&root.join("ffmpeg"), "exit 0");
        let key = Variable::new("CRI_KEY", "1");
        let config = format!(
            "input: {input:?}\noutput: {:?}\nretain_outputs: true\nffmpeg: {:?}\ncri_key_env: {}\n",
            root.join("export"),
            root.join("ffmpeg"),
            key.name(),
        );
        let config: ExportConfig = yaml_serde::from_str(&config).unwrap();
        let (_stop, receiver) = tokio::sync::watch::channel(false);
        let summary = config.run(ExportRuntime::default(), receiver).await;
        summary.unwrap()
    }

    /// The workers of an export have the stack size of the standard library. It is enough with
    /// optimizations; without them, the test runs in a process that asks for more.
    #[tokio::test]
    async fn the_deepest_fields_that_unity_rs_reads_are_exported() {
        const STACK: &str = "RUST_MIN_STACK";
        if cfg!(debug_assertions) && std::env::var_os(STACK).is_none() {
            let name = "the_deepest_fields_that_unity_rs_reads_are_exported";
            let mut command = child::command(module_path!(), name);
            let stack = (16 * 1024 * 1024).to_string();
            let output = command.env(STACK, stack).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(child::selected_tests(output.stdout.as_slice()), 1);
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let summary = export(root.path(), &bundle(DEEPEST)).await;
        assert!(summary.complete);
        let json = std::fs::read(root.path().join("export/00000/0_5.json")).unwrap();
        let expected = super::nested(super::OBJECT, DEEPEST).replace("null", "42");
        assert!(json == expected.into_bytes());
    }

    #[tokio::test]
    async fn an_object_with_deeper_fields_is_a_failed_resource() {
        let root = tempfile::tempdir().unwrap();
        let summary = export(root.path(), &bundle(DEEPEST + 1)).await;
        assert!(!summary.complete);
        assert_eq!(summary.failed, 1);
    }
}
