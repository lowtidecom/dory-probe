//! An MCP client for trying `dory mcp` on a bench with no agent (docs/148 §148.8 A3): starts `dory mcp ARGS..` as
//! a child process, lists the tools, and calls one (`check` by default). Changes no MCP client settings anywhere.
//!   cargo run --example mcp_client -- [--dory PATH] [--tool NAME] [--args JSON] -- ARGS..   (ARGS go to `dory mcp`)
//!   cargo run --example mcp_client -- -- --probe D63AAE3CF3F431C4
use dory_probe::mcp::Client;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let split = a.iter().position(|x| x == "--").unwrap_or(a.len());
    let (ours, theirs) = (&a[..split], a.get(split + 1..).unwrap_or(&[]));
    let get = |k: &str| ours.iter().position(|x| x == k).and_then(|i| ours.get(i + 1)).cloned();
    let dory = get("--dory").map(std::path::PathBuf::from).unwrap_or_else(|| {
        let me = std::env::current_exe().unwrap();
        // target/<profile>/examples/mcp_client -> target/<profile>/dory
        me.parent().unwrap().parent().unwrap().join(if cfg!(windows) { "dory.exe" } else { "dory" })
    });
    let tool = get("--tool").unwrap_or_else(|| "check".into());
    let args: serde_json::Value = get("--args").map(|s| serde_json::from_str(&s).expect("--args: JSON")).unwrap_or(serde_json::json!({}));
    let mut mcp_args = vec!["mcp".to_string()];
    mcp_args.extend(theirs.iter().cloned());
    let refs: Vec<&str> = mcp_args.iter().map(String::as_str).collect();
    let t0 = Instant::now();
    let (mut c, init) = Client::start(&dory, &refs).unwrap_or_else(|e| {
        eprintln!("mcp_client: {e}");
        std::process::exit(1)
    });
    println!("server: {} {} (protocol {}), {:.2} s", init["serverInfo"]["name"], init["serverInfo"]["version"], init["protocolVersion"], t0.elapsed().as_secs_f64());
    println!("instructions:\n  {}", init["instructions"].as_str().unwrap_or("").replace('\n', "\n  "));
    let tools = c.tools().expect("tools/list");
    println!("{} tools:", tools.len());
    for t in &tools {
        let ops = t["inputSchema"]["properties"]["op"]["enum"].as_array().map(|o| o.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("|")).unwrap_or_default();
        println!("  {:<13} {}{}", t["name"].as_str().unwrap_or(""), if ops.is_empty() { String::new() } else { format!("[{ops}] ") }, t["annotations"]);
    }
    let t1 = Instant::now();
    match c.call(&tool, args.clone(), Duration::from_secs(120)) {
        Ok(r) => {
            println!("{tool} {args}: {:.2} s", t1.elapsed().as_secs_f64());
            println!("{}", serde_json::to_string_pretty(&r).unwrap());
        }
        Err(e) => println!("{tool}: protocol error: {e}"),
    }
    let st = c.finish().expect("wait for the server");
    println!("server exit: {st}");
}
