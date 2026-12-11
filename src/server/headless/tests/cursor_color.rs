use super::*;

const OSC_SET_CURSOR_COLOR: &[u8] = b"\x1b]12;#a798d7\x07";
const OSC_RESET_CURSOR_COLOR: &[u8] = b"\x1b]112\x07";

struct CursorColorFixture {
    server: HeadlessServer,
    control_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    render_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    pane_id: crate::layout::PaneId,
}

fn cursor_color_fixture(cursor_color_opt_in: bool) -> CursorColorFixture {
    let mut server = test_headless_server();
    let mut workspace = crate::workspace::Workspace::test_new("cursor-color");
    let pane_id = workspace.focused_pane_id().expect("focused pane");
    workspace.insert_test_runtime(
        pane_id,
        crate::terminal::TerminalRuntime::test_with_screen_bytes(80, 24, b"$ "),
    );
    server.app.state.workspaces = vec![workspace];
    server.app.state.active = Some(0);
    server.app.state.selected = 0;
    server.app.state.mode = crate::app::Mode::Terminal;

    let (writer, control_rx, render_rx) = test_client_writer();
    let mut connection = ClientConnection::new(
        (80, 24),
        crate::kitty_graphics::HostCellSize::default(),
        1,
        RenderEncoding::SemanticFrame,
        Some(writer),
    );
    connection.endpoint_cursor_color = cursor_color_opt_in;
    server.clients.insert(1, connection);
    server.foreground_client_id = Some(1);
    server.sync_foreground_client_state();
    assert!(server.claim_unowned_shell_tab_geometry(1, true));

    CursorColorFixture {
        server,
        control_rx,
        render_rx,
        pane_id,
    }
}

/// Cursor-color controls that arrived since the last drain, in order.
fn drain_cursor_colors(control_rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> Vec<Option<String>> {
    let mut colors = Vec::new();
    while let Ok(bytes) = control_rx.recv_timeout(Duration::from_millis(50)) {
        let ServerMessage::EndpointControl { kind, data } = read_server_message(bytes) else {
            continue;
        };
        if kind != crate::protocol::endpoint::CURSOR_COLOR_KIND {
            continue;
        }
        let decoded: crate::protocol::endpoint::EndpointCursorColor =
            serde_json::from_str(&data).expect("decode cursor color");
        colors.push(decoded.color);
    }
    colors
}

#[tokio::test]
async fn opted_in_shell_receives_one_cursor_color_per_change() {
    let mut fixture = cursor_color_fixture(true);
    fixture.server.render_and_stream();
    // The first report always states the focused pane's color, so a client that
    // switched machines can never keep the previous machine's color.
    assert_eq!(drain_cursor_colors(&fixture.control_rx), vec![None]);

    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_SET_CURSOR_COLOR);
    fixture.server.render_and_stream();
    assert_eq!(
        drain_cursor_colors(&fixture.control_rx),
        vec![Some("#a798d7".to_owned())]
    );

    // Unchanged frames repeat neither the color nor a reset.
    fixture.server.render_and_stream();
    fixture.server.render_and_stream();
    assert!(drain_cursor_colors(&fixture.control_rx).is_empty());

    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_RESET_CURSOR_COLOR);
    fixture.server.render_and_stream();
    assert_eq!(drain_cursor_colors(&fixture.control_rx), vec![None]);

    shutdown_test_runtimes(&mut fixture.server);
    let _ = fixture.render_rx;
}

#[tokio::test]
async fn cursor_color_clears_when_focus_moves_to_a_pane_without_one() {
    let mut fixture = cursor_color_fixture(true);
    fixture.server.render_and_stream();
    let _ = drain_cursor_colors(&fixture.control_rx);

    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_SET_CURSOR_COLOR);
    fixture.server.render_and_stream();
    assert_eq!(
        drain_cursor_colors(&fixture.control_rx),
        vec![Some("#a798d7".to_owned())]
    );

    let focused =
        fixture.server.app.state.workspaces[0].test_split(ratatui::layout::Direction::Horizontal);
    fixture.server.app.state.workspaces[0].insert_test_runtime(
        focused,
        crate::terminal::TerminalRuntime::test_with_screen_bytes(40, 24, b"plain"),
    );
    assert_eq!(
        fixture.server.app.state.workspaces[0].tabs[0]
            .layout
            .focused(),
        focused
    );
    fixture.server.render_and_stream();
    assert_eq!(drain_cursor_colors(&fixture.control_rx), vec![None]);

    shutdown_test_runtimes(&mut fixture.server);
    let _ = fixture.render_rx;
}

#[tokio::test]
async fn shell_without_the_opt_in_receives_no_cursor_color() {
    let mut fixture = cursor_color_fixture(false);
    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_SET_CURSOR_COLOR);
    fixture.server.render_and_stream();
    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_RESET_CURSOR_COLOR);
    fixture.server.render_and_stream();

    assert!(drain_cursor_colors(&fixture.control_rx).is_empty());

    shutdown_test_runtimes(&mut fixture.server);
    let _ = fixture.render_rx;
}

#[tokio::test]
async fn pending_cursor_color_keeps_the_full_render_path_until_it_is_reported() {
    let mut fixture = cursor_color_fixture(true);
    fixture.server.render_and_stream();
    let _ = drain_cursor_colors(&fixture.control_rx);
    assert!(!fixture.server.has_pending_endpoint_cursor_color());

    write_shared_test_pane(&mut fixture.server, fixture.pane_id, OSC_SET_CURSOR_COLOR);
    assert!(
        fixture.server.has_pending_endpoint_cursor_color(),
        "a pending color must not be lost to the retained surface fast path"
    );

    fixture.server.render_and_stream();
    assert!(!fixture.server.has_pending_endpoint_cursor_color());
    assert_eq!(
        drain_cursor_colors(&fixture.control_rx),
        vec![Some("#a798d7".to_owned())]
    );

    shutdown_test_runtimes(&mut fixture.server);
    let _ = fixture.render_rx;
}
