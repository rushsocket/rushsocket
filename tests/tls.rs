use std::io::Write;
use std::net::TcpListener;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn occupied_private_port_fails_startup_without_falling_back() -> anyhow::Result<()> {
    let occupied = TcpListener::bind("127.0.0.1:0")?;
    let cfg = rushsocket::config::Config {
        port: 0,
        api_listen: Some(occupied.local_addr()?),
        metrics_enabled: false,
        ..Default::default()
    };
    let err = timeout(Duration::from_secs(5), rushsocket::server::run(cfg))
        .await?
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().map(|e| e.kind()),
        Some(std::io::ErrorKind::AddrInUse)
    );
    Ok(())
}

#[tokio::test]
async fn failed_tls_startup_releases_metrics_listener() -> anyhow::Result<()> {
    let metrics_addr = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let dir = tempfile::tempdir()?;
    let missing = dir.path().join("missing.pem").display().to_string();
    let cfg = rushsocket::config::Config {
        port: 0,
        metrics_port: metrics_addr.port(),
        ssl: rushsocket::config::SslConfig {
            enabled: true,
            cert_path: Some(missing.clone()),
            key_path: Some(missing),
        },
        ..Default::default()
    };
    let err = rushsocket::server::run(cfg).await.unwrap_err();
    assert_eq!(
        err.downcast_ref::<std::io::Error>().map(|e| e.kind()),
        Some(std::io::ErrorKind::NotFound)
    );
    timeout(Duration::from_secs(1), async {
        while TcpListener::bind(metrics_addr).is_err() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("metrics listener outlived the failed server");
    Ok(())
}

#[tokio::test]
async fn tls_listener_serves_ready_in_a_fresh_process() -> anyhow::Result<()> {
    check_tls_listeners(false).await
}

#[tokio::test]
async fn both_split_listeners_use_tls_and_only_private_serves_http_api() -> anyhow::Result<()> {
    check_tls_listeners(true).await
}

async fn check_tls_listeners(split: bool) -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let api = split
        .then(|| TcpListener::bind("127.0.0.1:0"))
        .transpose()?;
    let mut config = tempfile::Builder::new().suffix(".toml").tempfile()?;
    let mut http_addr = addr;
    if let Some(api) = &api {
        http_addr = api.local_addr()?;
        writeln!(config, r#"api_listen = "{http_addr}""#)?;
    }
    writeln!(
        config,
        r#"
host = "127.0.0.1"
port = {}
metrics_enabled = false
[ssl]
enabled = true
cert_path = "localhost.pem"
key_path = "localhost-key.pem"
[[apps]]
id = "tls-test"
key = "test-key"
secret = "test-secret"
webhook_url = "https://localhost/webhook"
"#,
        addr.port()
    )?;

    let mut command = Command::new(env!("CARGO_BIN_EXE_rushsocket"));
    command
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tls"))
        .arg("--config")
        .arg(config.path())
        .kill_on_drop(true);

    #[cfg(target_os = "linux")]
    let (_notify_dir, notify_socket) = {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("notify.sock");
        let socket = tokio::net::UnixDatagram::bind(&path)?;
        command.env("NOTIFY_SOCKET", path);
        // A failed bind must exit without telling systemd the unit is ready.
        assert!(
            !timeout(Duration::from_secs(10), command.status())
                .await??
                .success()
        );
        let mut data = [0u8; 128];
        assert_eq!(
            socket.try_recv(&mut data).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        (dir, socket)
    };

    drop(listener);
    drop(api);
    let mut server = command.spawn()?;
    #[cfg(target_os = "linux")]
    {
        let mut data = [0u8; 128];
        let size = timeout(Duration::from_secs(10), notify_socket.recv(&mut data)).await??;
        assert!(
            std::str::from_utf8(&data[..size])?
                .lines()
                .any(|line| line == "READY=1")
        );
    }
    timeout(Duration::from_secs(10), async {
        while TcpStream::connect(addr).await.is_err() {
            if let Some(status) = server.try_wait()? {
                anyhow::bail!("TLS listener exited during startup: {status}");
            }
            sleep(Duration::from_millis(20)).await;
        }
        anyhow::Ok(())
    })
    .await??;

    let cert = reqwest::Certificate::from_pem(include_bytes!("fixtures/tls/localhost.pem"))?;
    // The test client runs in a different process from the server.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .add_root_certificate(cert)
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    if split {
        for path in ["/ready", "/apps/tls-test/channels"] {
            let res = client.get(format!("https://{addr}{path}")).send().await?;
            assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);
        }
        let res = client
            .get(format!("https://{http_addr}/apps/tls-test/channels"))
            .send()
            .await?;
        assert_eq!(res.status(), reqwest::StatusCode::UNAUTHORIZED);
    }
    let response = client
        .get(format!("https://{http_addr}/ready"))
        .send()
        .await?;
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await?, "OK");
    server.kill().await?;
    Ok(())
}
