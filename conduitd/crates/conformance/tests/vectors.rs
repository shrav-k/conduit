use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

include!(concat!(env!("OUT_DIR"), "/cases.rs"));

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn run(id: &'static str) {
    // This vector traverses a deeply nested schema in debug builds.
    if id == "sections-secret-long-chain" {
        let thread = std::thread::Builder::new()
            .name(id.into())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || run_case(id))
            .expect("start the long-chain vector");
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
    } else {
        run_case(id);
    }
}

fn run_case(id: &str) {
    let report =
        conduit_conformance::run_exact(&repository(), id).unwrap_or_else(|e| panic!("{e}"));
    if let Some(failure) = report.expected_failures.first() {
        println!(
            "EXPECTED FAILURE {id}: {}\n{}",
            failure.reason, failure.error
        );
    }
}

#[test]
fn inventory_matches_discovery() {
    let discovered =
        conduit_conformance::inventory(&repository()).unwrap_or_else(|e| panic!("{e}"));
    let generated: BTreeMap<_, _> = GENERATED
        .iter()
        .map(|(id, file)| (id.to_string(), file.to_string()))
        .collect();
    assert_eq!(generated.len(), GENERATED.len(), "duplicate generated case");
    assert_eq!(
        generated, discovered,
        "case added, moved or removed: rebuild the index and tests"
    );
    let ids = discovered;
    for required in [
        "archives-manifest-file-parent",
        "archives-manifest-missing-parent",
        "archives-manifest-directory-parent",
        "archives-link-expansions-39",
        "archives-link-expansions-40",
        "archives-link-expansions-41",
        "archives-template-contract-holder",
        "archives-object-contract-holder",
        "archives-template-implementation-holder",
        "archives-object-implementation-holder",
        "archives-project-unheld",
        "archives-no-project-holder",
        "archives-package-holder",
        "archives-registered-project-holder",
        "archives-dot-entry",
        "archives-nested-document",
        "archives-symlink",
        "archives-hardlink",
        "archives-program",
        "archives-wrong-address",
        "archives-wrong-version",
        "archives-object",
        "archives-traversal",
        "archives-absolute",
        "archives-link-escape",
        "archives-link-absolute",
        "archives-hardlink-escape",
        "archives-indirect-link-escape",
        "archives-link-cycle",
        "archives-dangling",
        "archives-invalid-document",
        "archives-nested-manifest",
        "archives-not-gzip",
        "archives-not-tar",
        "archives-missing-dependency",
        "archives-wrong-digest",
        "archives-digest-format",
        "archives-invalid-version",
        "archives-unavailable",
        "archives-s1",
        "packages-s1",
        "packages-s1-missing",
        "packages-s1-digest-mismatch",
        "packages-duplicate-exports",
        "packages-exact",
        "packages-missing",
        "packages-version-mismatch",
        "packages-digest-mismatch",
        "packages-private-export",
        "packages-core-snapshot",
        "packages-core-pin",
        "packages-core-project-address",
        "packages-core-no-manifest",
        "packages-independent-manifests",
        "packages-digest-order-and-templates",
        "packages-relative-fetch-directory",
        "packages-relative-program-directory",
        "packages-binding-nullable-parent",
        "packages-qualified-implementation-override",
        "packages-relative-program-parent-traversal",
        "e05-closed",
        "e05-missing-contract",
        "e05-root-local",
        "e05-secret-omitted",
        "e05-target-version",
        "e05-control-local-targets",
        "schema-pattern-property-ref",
        "schema-applicator-defaults",
        "schema-conflicting-defaults",
        "schema-equal-defaults",
        "e05-local",
        "e05-two-contexts",
        "e05-recursive",
        "e05-siblings",
        "e05-escaping",
        "e05-core-register",
        "e05-core-replace",
        "e05-handle",
        "e05-control",
        "e05-control-absent-template",
        "e05-control-absent-type",
        "e05-root-key",
        "schema-pattern-properties",
        "schema-defaults",
        "schema-invalid-default",
        "schema-root-ref-default",
        "schema-map-default",
        "schema-array-defaults",
        "schema-conditional-default",
        "schema-nested-key-allowed",
        "schema-formats",
        "schema-literal-data",
        "schema-reference-kind",
        "agents-v2-defaults",
        "contracts-client-ids-shared",
        "loader-schema-attribution",
        "loader-depth-limit",
        "loader-string-values",
        "loader-format-letter-case",
        "loader-leading-bom",
    ] {
        assert!(
            ids.contains_key(required),
            "required work-order case absent: {required}"
        );
    }
}

#[test]
fn one_and_four_threads_report_the_same_fields() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let sequential =
        conduit_conformance::run_matching_with_threads(&repository, "archives-", 1).unwrap();
    assert!(sequential.passed.len() >= 10);
    let parallel =
        conduit_conformance::run_matching_with_threads(&repository, "archives-", 4).unwrap();
    assert_eq!(sequential, parallel);
}
