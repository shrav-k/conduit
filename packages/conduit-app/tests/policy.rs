use conduit_app::COMMANDS;
use std::collections::{BTreeMap, BTreeSet};
use tauri_utils::{
    acl::{self, APP_ACL_KEY, ExecutionContext, manifest::Manifest, resolved::Resolved},
    config::Config,
    platform::Target,
};

const CONFIG: &str = include_str!("../tauri.conf.json");

#[test]
fn compiled_window_matrix() {
    let config: Config = serde_json::from_str(CONFIG).unwrap();
    let manifest = Manifest::new(
        vec![serde_json::from_str(include_str!("../permissions/reader.json")).unwrap()],
        None,
    );
    let capabilities = acl::build::parse_capabilities("capabilities/*.json").unwrap();
    assert_eq!(capabilities.len(), 2);
    let selected = acl::get_capabilities(&config, capabilities, None).unwrap();
    let acl = Resolved::resolve(
        &BTreeMap::from([(APP_ACL_KEY.into(), manifest)]),
        selected,
        Target::MacOS,
    )
    .unwrap();
    assert!(acl.has_app_acl && acl.global_scope.is_empty() && acl.command_scope.is_empty());
    let matrix = [
        ("refresh", "main"),
        ("select_entry", "main"),
        ("submit_read", "main"),
        ("open_records", "main"),
        ("records_page", "records"),
    ];
    assert_eq!(
        COMMANDS.iter().copied().collect::<BTreeSet<_>>(),
        matrix.iter().map(|p| p.0).collect()
    );
    assert_eq!(acl.allowed_commands.len(), matrix.len());
    for (command, window) in matrix {
        let rules = &acl.allowed_commands[command];
        assert_eq!(rules.len(), 1);
        let rule = &rules[0];
        assert!(matches!(rule.context, ExecutionContext::Local));
        assert!(rule.webviews.is_empty());
        assert_eq!(rule.windows.len(), 1);
        assert_eq!(rule.windows[0].as_str(), window);
        println!("{window} allows {command}");
    }
}

#[test]
fn local_assets_only() {
    let config: Config = serde_json::from_str(CONFIG).unwrap();
    assert!(config.build.dev_url.is_none() && config.app.windows.is_empty());
    assert!(!config.app.with_global_tauri && config.app.security.freeze_prototype);
    assert!(!config.app.security.asset_protocol.enable);
    let csp = config.app.security.csp.unwrap().to_string();
    assert_eq!(
        csp,
        "default-src 'none'; base-uri 'none'; frame-ancestors 'none'; frame-src 'none'; object-src 'none'; form-action 'none'; script-src 'self'; style-src 'self'; connect-src ipc:; worker-src 'none'"
    );
    let config: serde_json::Value = serde_json::from_str(CONFIG).unwrap();
    assert_eq!(
        config["app"]["security"]["dangerousDisableAssetCspModification"],
        false
    );
    assert_eq!(config["build"]["frontendDist"], "ui/dist");
    assert!(config.get("plugins").is_none());
}
