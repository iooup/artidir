//! Telling a client that the tools changed (`spec/mcp.md` §4): the
//! host watches every visible app's manifest and entry, and the Agents
//! settings, and a change that alters the tool list reaches a stateless
//! client's `subscriptions/listen` stream and a session that initialized;
//! one that alters nothing is not told.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::McpGrants;
use artidir_mcp::{Options, Server};
use common::{Client, Scratch, connect, dispatcher, shown, workspace};
use rmcp::model::{ServerNotification, SubscriptionFilter};
use rmcp::service::{NotificationContext, Subscription};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;

/// How long a change may take to reach a client: the watcher, the
/// coalescing window, and the core's answers.
const WITHIN: Duration = Duration::from_secs(10);
/// How long a change that alters nothing stays unannounced.
const QUIET: Duration = Duration::from_millis(1500);

async fn listening(client: &Client) -> Subscription {
    let subscription = client
        .listen(SubscriptionFilter::builder().tools_list_changed().build())
        .await
        .unwrap();
    assert_eq!(subscription.acknowledged().tools_list_changed, Some(true));
    subscription
}

/// The next change the stream carries, within `WITHIN`.
async fn changed(subscription: &mut Subscription) -> bool {
    match tokio::time::timeout(WITHIN, subscription.next()).await {
        Ok(Ok(Some(ServerNotification::ToolListChangedNotification(_)))) => true,
        other => panic!("no tools/list_changed: {other:?}"),
    }
}

/// Nothing on the stream for `QUIET`.
async fn quiet(subscription: &mut Subscription) -> bool {
    tokio::time::timeout(QUIET, subscription.next())
        .await
        .is_err()
}

async fn names(client: &Client) -> Vec<String> {
    client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manifest_that_breaks_or_mends_changes_the_tools_and_data_does_not() {
    let s = workspace();
    let client = connect(dispatcher(&s), shown(), true).await;
    let mut stream = listening(&client).await;
    assert!(names(&client).await.contains(&"app_main_tasks".to_owned()));

    s.file("ws/apps/tasks/data/board.json", "{ \"n\": 7 }\n");
    assert!(quiet(&mut stream).await, "data is not a tool");

    s.file("ws/apps/tasks/arti.json", "{ not json");
    assert!(changed(&mut stream).await);
    assert!(
        !names(&client).await.contains(&"app_main_tasks".to_owned()),
        "an ignored manifest is not exposed"
    );

    s.file(
        "ws/apps/broken/arti.json",
        r#"{ "arti": 2, "name": "Mended" }"#,
    );
    assert!(
        changed(&mut stream).await,
        "a visible app whose manifest became valid"
    );
    assert!(names(&client).await.contains(&"app_main_broken".to_owned()));

    s.file(
        "ws/apps/broken/arti.json",
        r#"{ "arti": 2, "name": "Mended" }"#,
    );
    assert!(
        quiet(&mut stream).await,
        "the same manifest again alters nothing"
    );

    std::fs::remove_file(s.0.join("ws/apps/web/app.html")).unwrap();
    assert!(changed(&mut stream).await, "an entry that is gone");
    assert!(!names(&client).await.contains(&"app_main_web".to_owned()));
    drop(stream);
    client.cancel().await.unwrap();
}

/// Between the changes it hears of, the host answers from the apps it
/// kept, since working them out reads every visible app's folder: a folder
/// that becomes an app where nothing is watched is exposed from the next
/// change.
#[tokio::test(flavor = "multi_thread")]
async fn the_apps_are_kept_until_a_change_lets_them_go() {
    let s = workspace();
    let options = Options {
        grants: McpGrants {
            read_all: true,
            apps: vec!["main:apps".into()],
            ..McpGrants::default()
        },
        ..Options::default()
    };
    let client = connect(dispatcher(&s), options, true).await;
    let mut stream = listening(&client).await;
    assert!(names(&client).await.contains(&"app_main_tasks".to_owned()));

    s.file("ws/apps/fresh/app.html", "<p>fresh");
    assert!(
        quiet(&mut stream).await,
        "nothing watches where it appeared"
    );
    assert!(
        !names(&client).await.contains(&"app_main_fresh".to_owned()),
        "the apps kept"
    );

    s.file(
        "ws/apps/tasks/arti.json",
        r#"{ "arti": 2, "name": "Chores" }"#,
    );
    assert!(changed(&mut stream).await);
    assert!(
        names(&client).await.contains(&"app_main_fresh".to_owned()),
        "let go by the change, and worked out again"
    );
    drop(stream);
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_in_the_agents_settings_changes_the_tools_at_once() {
    let s = workspace();
    let client = connect(
        dispatcher(&s),
        Options {
            from_settings: true,
            ..Options::default()
        },
        true,
    )
    .await;
    let mut stream = listening(&client).await;
    assert!(!names(&client).await.contains(&"app_main_tasks".to_owned()));

    s.file(
        "state/agents.json",
        &json!({"version": 1, "apps": [{"ref": "main:apps/tasks", "visible": true}]}).to_string(),
    );
    assert!(changed(&mut stream).await, "without a call first");
    assert!(names(&client).await.contains(&"app_main_tasks".to_owned()));

    s.file(
        "state/agents.json",
        &json!({"version": 1, "apps": [{"ref": "main:apps/tasks", "visible": true, "edit": true}]})
            .to_string(),
    );
    assert!(
        changed(&mut stream).await,
        "editing adds arti_save and arti_delete"
    );
    assert!(names(&client).await.contains(&"arti_delete".to_owned()));
    drop(stream);
    client.cancel().await.unwrap();
}

/// A client that initialized and notes each `tools/list_changed`.
#[derive(Clone)]
struct Noting(mpsc::UnboundedSender<()>);

impl ClientHandler for Noting {
    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let _ = self.0.send(());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_initialized_hears_it_as_a_notification() {
    let s: Scratch = workspace();
    let server = Server::new(dispatcher(&s), shown()).unwrap();
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let (read, write) = tokio::io::split(server_io);
        let transport = (server.reader(read), server.writer(write));
        if let Ok(running) = server.serve(transport).await {
            let _ = running.waiting().await;
        }
    });
    let (noted, mut heard) = mpsc::unbounded_channel();
    let client = Noting(noted).serve(client_io).await.unwrap();
    assert!(
        client
            .peer_info()
            .and_then(|info| info.capabilities.tools.as_ref()?.list_changed)
            .unwrap_or(false),
        "the capability is advertised"
    );
    s.file("ws/apps/tasks/arti.json", "{ not json");
    let told = tokio::time::timeout(WITHIN, heard.recv()).await;
    assert!(matches!(told, Ok(Some(()))), "{told:?}");
    client.cancel().await.unwrap();
}
