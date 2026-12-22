#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // an AI agent starts this as its MCP server: no window, just stdin and stdout
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return pilotlight_lib::agent::mcp::run();
    }
    pilotlight_lib::run()
}
