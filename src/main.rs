//! Splash inference plugin for Mesh (Apple Silicon only).
//!
//! `serve` fetches a pinned Splash release once, then runs `splash serve` on a
//! private loopback port and registers it with Mesh as a managed
//! OpenAI-compatible endpoint. A separate watchdog process reaps Splash if Mesh
//! SIGKILLs the plugin.

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use mesh_llm_plugin::{PluginMetadata, PluginRuntime, PluginStartupPolicy, plugin_server_info};
use std::{os::fd::AsFd, path::PathBuf, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

const SPLASH_VERSION: &str = "1.9.0";
const SPLASH_ASSET: &str = "splash-1.9.0-arm64-macos26.tar.gz";
const SPLASH_SHA256: &str = "96a41123b4618e9023dbea8360a407200884be4b99f16c18652344a395a8bfe3";
const DEFAULT_MODEL: &str = "unsloth/Inkling-2-Mini-GGUF:UD-Q4_K_M";

#[derive(Parser)]
#[command(version, about = "Splash inference plugin for Mesh (Apple Silicon)")]
struct Args {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run as a Mesh plugin: fetch Splash if needed, then serve the model.
    Serve {
        /// Hugging Face model for Splash, OWNER/REPO[:GGUF_VARIANT].
        #[arg(long, default_value = DEFAULT_MODEL)]
        model: String,
        /// Max context tokens (default: Splash picks from memory).
        #[arg(long)]
        context: Option<u32>,
        /// Use an existing unpacked Splash release instead of the pinned download.
        #[arg(long)]
        runtime: Option<PathBuf>,
        /// Extra arguments passed to `splash serve` verbatim.
        #[arg(last = true)]
        extra: Vec<String>,
        /// Run without Mesh (prints the endpoint on stderr).
        #[arg(long)]
        standalone: bool,
    },
    #[command(hide = true)]
    WatchBackend {
        runtime: PathBuf,
        parent: u32,
        #[arg(last = true)]
        args: Vec<String>,
    },
}

fn plugin(url: String) -> mesh_llm_plugin::SimplePlugin {
    let name = "splash-plugin";
    mesh_llm_plugin::plugin! {
        metadata: PluginMetadata::new(name, env!("CARGO_PKG_VERSION"), plugin_server_info(
            name, env!("CARGO_PKG_VERSION"), "Splash", "Managed local Splash inference", None::<String>)),
        startup_policy: PluginStartupPolicy::Any,
        inference: [mesh_llm_plugin::inference::provider("splash", url)],
    }
    .on_initialize(|request, _| {
        Box::pin(async move {
            if request.host_protocol_version != mesh_llm_plugin::PROTOCOL_VERSION {
                return Err(mesh_llm_plugin::PluginError::internal(format!(
                    "incompatible Mesh plugin protocol: host={}, plugin={}",
                    request.host_protocol_version,
                    mesh_llm_plugin::PROTOCOL_VERSION
                )));
            }
            Ok(())
        })
    })
}

fn splash_args(model: &str, context: Option<u32>, port: u16, extra: &[String]) -> Vec<String> {
    let mut args: Vec<String> = ["serve", "--model", model, "--host", "127.0.0.1", "--port"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    args.push(port.to_string());
    args.push("--no-webui".into());
    if let Some(context) = context {
        args.extend(["--max-context".into(), context.to_string()]);
    }
    args.extend(extra.iter().cloned());
    args
}

fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("HOME").context("HOME is not set")?,
    ))
}

/// Download + verify + unpack the pinned Splash release into
/// ~/.mesh-llm/runtimes/splash-<version>. Cheap when already present.
async fn ensure_runtime() -> Result<PathBuf> {
    let base = home()?.join(".mesh-llm/runtimes");
    let dir = base.join(format!("splash-{SPLASH_VERSION}"));
    if dir.join("install/launcher.py").is_file() {
        return Ok(dir);
    }
    std::fs::create_dir_all(&base)?;
    let tarball = base.join(SPLASH_ASSET);
    let url = format!(
        "https://github.com/incoai/splash/releases/download/{SPLASH_VERSION}/{SPLASH_ASSET}"
    );
    eprintln!("splash: downloading Splash {SPLASH_VERSION} (~120 MB) from {url}");
    let stderr =
        || -> Result<Stdio> { Ok(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?)) };
    let status = Command::new("/usr/bin/curl")
        .args(["-fL", "--retry", "3", "-C", "-", "-o"])
        .arg(&tarball)
        .arg(&url)
        .stdout(stderr()?)
        .kill_on_drop(true)
        .status()
        .await?;
    ensure!(status.success(), "downloading Splash failed ({status})");
    let out = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&tarball)
        .output()
        .await?;
    let sum = String::from_utf8_lossy(&out.stdout);
    if !sum.starts_with(SPLASH_SHA256) {
        let _ = std::fs::remove_file(&tarball);
        bail!("Splash download checksum mismatch: {sum}");
    }
    let staging = base.join(format!(".splash-{SPLASH_VERSION}.tmp"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let status = Command::new("/usr/bin/tar")
        .args(["-xzf"])
        .arg(&tarball)
        .arg("-C")
        .arg(&staging)
        .arg("--strip-components=1")
        .status()
        .await?;
    ensure!(status.success(), "unpacking Splash failed ({status})");
    std::fs::rename(&staging, &dir)?;
    let _ = std::fs::remove_file(&tarball);
    ensure!(
        dir.join("install/launcher.py").is_file(),
        "Splash release layout changed"
    );
    Ok(dir)
}

async fn wait_ready(child: &mut Child, url: &str) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    // First start may download multi-GB weights; allow up to 2 hours.
    for _ in 0..7200 {
        if let Some(status) = child.try_wait()? {
            bail!("splash exited during startup: {status}");
        }
        if let Ok(response) = client.get(format!("{url}/models")).send().await
            && response.status().is_success()
            && let Ok(body) = response.json::<serde_json::Value>().await
            && body["data"].as_array().is_some_and(|d| !d.is_empty())
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    bail!("splash did not list a model within the startup deadline")
}

async fn serve(
    model: String,
    context: Option<u32>,
    runtime: Option<PathBuf>,
    extra: Vec<String>,
    standalone: bool,
) -> Result<()> {
    ensure!(
        cfg!(all(target_os = "macos", target_arch = "aarch64")),
        "Splash runs on Apple Silicon Macs only"
    );
    ensure!(
        standalone || std::env::var_os("MESH_LLM_PLUGIN_ENDPOINT").is_some(),
        "serve must be launched by Mesh as a plugin (or pass --standalone)"
    );
    let port = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let url = format!("http://127.0.0.1:{port}/v1");
    let initialized = std::sync::Arc::new(tokio::sync::Notify::new());
    let ready = initialized.clone();
    let plugin = plugin(url.clone()).on_initialized(move |_| {
        ready.notify_one();
        Box::pin(async { Ok(()) })
    });
    let connection = PluginRuntime::run(plugin);
    tokio::pin!(connection);
    if !standalone {
        tokio::select! {
            result = &mut connection => return result,
            _ = initialized.notified() => {},
            _ = shutdown_signal() => return Ok(()),
            _ = tokio::time::sleep(Duration::from_secs(15)) => bail!("Mesh initialization timed out"),
        }
    }
    let child_slot: std::sync::Arc<tokio::sync::Mutex<Option<Child>>> = Default::default();
    let backend = {
        let child_slot = child_slot.clone();
        let url = url.clone();
        async move {
            let runtime = match runtime {
                Some(dir) => dir.canonicalize().context("--runtime not found")?,
                None => ensure_runtime().await?,
            };
            let child = Command::new(std::env::current_exe()?)
                .arg("watch-backend")
                .arg(&runtime)
                .arg(std::process::id().to_string())
                .arg("--")
                .args(splash_args(&model, context, port, &extra))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .kill_on_drop(true)
                .spawn()
                .context("start splash watchdog")?;
            eprintln!("splash: starting {model} at {url} (first run downloads weights)");
            let mut guard = child_slot.lock().await;
            let child = guard.insert(child);
            wait_ready(child, &url).await?;
            eprintln!("splash: ready at {url}");
            let status = child.wait().await?;
            bail!("splash exited: {status}")
        }
    };
    let result = if standalone {
        tokio::select! { r = backend => r, _ = shutdown_signal() => Ok(()) }
    } else {
        tokio::select! {
            r = &mut connection => r,
            r = backend => r,
            _ = shutdown_signal() => Ok(()),
        }
    };
    if let Some(mut child) = child_slot.lock().await.take()
        && child.try_wait()?.is_none()
    {
        if let Some(pid) = child.id() {
            // SAFETY: signalling only the watchdog child we own.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        child.wait().await?;
    }
    result
}

/// Survives a SIGKILL of the plugin and reaps Splash (and its engine group).
async fn watch_backend(runtime: PathBuf, parent: u32, args: Vec<String>) -> Result<()> {
    // SAFETY: getppid has no preconditions.
    let parent_alive = || unsafe { libc::getppid() as u32 == parent };
    ensure!(parent_alive(), "plugin already exited");
    let python = runtime.join("python/bin/python3");
    let mut child = Command::new(&python)
        .arg(runtime.join("install/launcher.py"))
        .args(&args)
        .current_dir(&runtime)
        .env("PYTHONPATH", &runtime)
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
        .stderr(Stdio::inherit())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("run {}", python.display()))?;
    let pgid = child.id().map(|p| p as i32);
    let result = tokio::select! {
        status = child.wait() => bail!("splash exited: {}", status?),
        _ = async { while parent_alive() { tokio::time::sleep(Duration::from_millis(200)).await } } => Ok(()),
        _ = shutdown_signal() => Ok(()),
    };
    if let Some(pgid) = pgid {
        // SAFETY: the group was created for this Splash launcher.
        unsafe { libc::kill(-pgid, libc::SIGTERM) };
        for _ in 0..50 {
            if child.try_wait()?.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    }
    let _ = child.wait().await;
    result
}

async fn shutdown_signal() {
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    } else {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    match Args::parse().command {
        Commands::Serve {
            model,
            context,
            runtime,
            extra,
            standalone,
        } => serve(model, context, runtime, extra, standalone).await,
        Commands::WatchBackend {
            runtime,
            parent,
            args,
        } => watch_backend(runtime, parent, args).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_llm_plugin::Plugin;

    #[test]
    fn splash_command_is_loopback_without_webui() {
        let a = splash_args(
            DEFAULT_MODEL,
            Some(8192),
            4242,
            &["--kv-format".into(), "bf16".into()],
        );
        assert_eq!(
            a,
            [
                "serve",
                "--model",
                DEFAULT_MODEL,
                "--host",
                "127.0.0.1",
                "--port",
                "4242",
                "--no-webui",
                "--max-context",
                "8192",
                "--kv-format",
                "bf16"
            ]
        );
    }

    #[test]
    fn defaults_to_inkling_mini() {
        let Commands::Serve { model, .. } =
            Args::try_parse_from(["splash", "serve"]).unwrap().command
        else {
            panic!()
        };
        assert_eq!(model, DEFAULT_MODEL);
    }

    #[test]
    fn manifest_is_managed_openai_provider() {
        let m = plugin("http://127.0.0.1:1/v1".into()).manifest().unwrap();
        assert_eq!(m.endpoints.len(), 1);
        assert!(m.endpoints[0].managed_by_plugin);
        assert_eq!(
            m.endpoints[0].protocol.as_deref(),
            Some("openai_compatible")
        );
    }
}
