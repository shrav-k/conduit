#[test]
fn all_portable_cases_pass() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let reports = conduit_conformance::run_suite(&repository).unwrap_or_else(|e| panic!("{e}"));
    let ids: std::collections::BTreeSet<_> = reports
        .passed
        .iter()
        .map(|r| r.id.as_str())
        .chain(reports.expected_failures.iter().map(|r| r.id.as_str()))
        .collect();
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
        "loader-schema-attribution",
        "loader-depth-limit",
        "loader-string-values",
        "loader-format-letter-case",
        "loader-leading-bom",
    ] {
        assert!(
            ids.contains(required),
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
