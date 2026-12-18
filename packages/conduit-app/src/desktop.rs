use conduit_app::{Bridge, Caller, Local};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    ipc::{Invoke, InvokeBody},
    webview::{NewWindowResponse, PermissionResponse},
};

fn window(app: &AppHandle, caller: Caller) -> tauri::Result<()> {
    let (label, title, path, url) = match caller {
        Caller::Main => ("main", "Conduit", "index.html", "tauri://localhost/"),
        Caller::Records => (
            "records",
            "Records",
            "records.html",
            "tauri://localhost/records.html",
        ),
    };
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(path.into()))
        .title(title)
        .inner_size(1440., 839.)
        .min_inner_size(600., 460.)
        .disable_drag_drop_handler()
        .incognito(true)
        .devtools(false)
        .on_navigation(move |to| to.as_str() == url)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_permission_request(|_, _| PermissionResponse::Deny)
        .build()?;
    Ok(())
}

// Consume the whole body. Named argument extraction would silently ignore extra
// top-level keys. Resolve directly inside Session::read, never on an event channel.
fn invoke(call: Invoke) -> bool {
    let webview = call.message.webview();
    let Ok(caller) = Caller::from_labels(webview.window().label(), webview.label()) else {
        call.resolver.reject(Local::Binding);
        return true;
    };
    if call.acl.as_ref().is_none_or(Vec::is_empty) {
        call.resolver.reject(Local::Binding);
        return true;
    }
    let InvokeBody::Json(body) = call.message.payload() else {
        call.resolver.reject(Local::Input);
        return true;
    };
    let body = body.clone();
    let command = call.message.command().to_owned();
    let app = webview.app_handle().clone();
    let resolver = call.resolver;
    tauri::async_runtime::spawn(async move {
        let delivery = resolver.clone();
        let bridge = app.state::<Bridge>();
        let result = bridge
            .dispatch(
                caller,
                &command,
                body,
                || window(&app, Caller::Records).map_err(|_| Local::Unavailable),
                move |value| delivery.resolve(value),
            )
            .await;
        if let Err(reason) = result {
            resolver.reject(reason);
        }
        if bridge
            .reader
            .as_ref()
            .is_some_and(|reader| !reader.active())
        {
            // The calling page clears itself on the direct refusal. Remove the other
            // page too, without a cross-window event or a copy of the refusal.
            match caller {
                Caller::Main => {
                    if let Some(other) = app.get_webview_window("records") {
                        let _ = other.destroy();
                    }
                }
                Caller::Records => {
                    if let Some(other) = app.get_webview_window("main") {
                        let _ = other.reload();
                    }
                }
            }
        }
    });
    true
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let bridge = app.path().app_local_data_dir().ok()
                .and_then(|dir| conduit_app::Reader::installed(dir).ok())
                .map(Bridge::bound).unwrap_or_default();
            app.manage(bridge);
            window(app.handle(), Caller::Main)?;
            Ok(())
        })
        .invoke_handler(invoke)
        .on_window_event(|window, event| {
            if !matches!(event, WindowEvent::Destroyed) {
                return;
            }
            let bridge = window.state::<Bridge>();
            match window.label() {
                "main" => {
                    if let Some(reader) = &bridge.reader {
                        let _ = reader.invalidate();
                    }
                    if let Some(records) = window.get_webview_window("records") {
                        let _ = records.destroy();
                    }
                }
                "records" => {
                    if let Some(reader) = &bridge.reader {
                        let _ = reader.close_records();
                    }
                }
                _ => (),
            }
        })
        .run(tauri::generate_context!())
        .expect("The local reader could not start. Check the bundled resources and window policy (D-74).");
}
