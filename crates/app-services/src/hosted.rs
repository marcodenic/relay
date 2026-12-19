//! Hosted chat. Keep the session secret and the reconnect cursor inside the client.
use anyhow::{Context, Result, bail, ensure};
use futures::{SinkExt, StreamExt};
use reqwest::{Client, RequestBuilder, StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{connect_async, tungstenite::Message};

pub const DEFAULT_SERVER: &str = "https://openagentry.com";

#[derive(Clone)]
pub struct Hosted {
    http: Client,
    origin: Url,
    token: String,
}

fn origin(server: &str) -> Result<Url> {
    let explicit = server.contains("://");
    let mut url = if explicit {
        Url::parse(server)?
    } else {
        Url::parse(&format!("https://{server}"))?
    };
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() == "/"
            && (url.scheme() == "https" || local && url.scheme() == "http"),
        "expected an HTTPS server or loopback address"
    );
    if local && !explicit {
        url.set_scheme("http").unwrap();
    }
    Ok(url)
}

async fn request(req: RequestBuilder) -> Result<Value> {
    let res = req.send().await?;
    match res.status() {
        StatusCode::NO_CONTENT => Ok(Value::Null),
        s if s.is_success() => Ok(res.json().await?),
        s => {
            let reason = res.text().await?;
            bail!(
                "{s} {}",
                reason
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect::<String>()
            )
        }
    }
}

impl Hosted {
    pub fn with_token(server: &str, token: String) -> Result<Self> {
        let origin = origin(server)?;
        let http = Client::builder()
            .redirect(Policy::none())
            .user_agent("Relay/0.1")
            .timeout(Duration::from_secs(12))
            .build()?;
        Ok(Self {
            http,
            origin,
            token,
        })
    }

    pub async fn register(server: &str, nick: &str) -> Result<Self> {
        let mut client = Self::with_token(server, String::new())?;
        let response = request(
            client
                .http
                .post(client.endpoint("register"))
                .json(&json!({"name":nick})),
        )
        .await?;
        client.token = response["token"]
            .as_str()
            .context("missing session token")?
            .to_owned();
        Ok(client)
    }

    pub async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        request(
            self.http
                .get(self.endpoint(path))
                .bearer_auth(&self.token)
                .query(query),
        )
        .await
    }

    pub async fn post(&self, path: &str, data: Value) -> Result<Value> {
        request(
            self.http
                .post(self.endpoint(path))
                .bearer_auth(&self.token)
                .json(&data),
        )
        .await
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut url = self.origin.clone();
        url.set_path(path);
        url
    }

    pub async fn quit(&self) -> Result<()> {
        request(
            self.http
                .delete(self.endpoint("session"))
                .bearer_auth(&self.token),
        )
        .await?;
        Ok(())
    }

    pub async fn listen(&self, mut after: u64, mut emit: impl FnMut(Value)) -> Result<()> {
        let mut url = self.endpoint("ws");
        url.set_scheme(if self.origin.scheme() == "https" {
            "wss"
        } else {
            "ws"
        })
        .unwrap();
        let mut delay = 1;
        loop {
            let connect = async {
                let (mut ws, _) = connect_async(url.as_str()).await?;
                ws.send(Message::text(
                    json!({"token":self.token,"after":after}).to_string(),
                ))
                .await?;
                Ok::<_, anyhow::Error>(ws)
            };
            if let Ok(Ok(mut ws)) = timeout(Duration::from_secs(12), connect).await {
                // Reading again flushes tungstenite's automatic pong.
                while let Ok(Some(Ok(frame))) = timeout(Duration::from_secs(60), ws.next()).await {
                    let Message::Text(text) = frame else { continue };
                    let event: Value = serde_json::from_str(&text)?;
                    match event["type"].as_str() {
                        Some("ready") => delay = 1,
                        Some("join" | "part" | "nick" | "quit" | "resync") => {}
                        Some("message") => {
                            let id = event["message"]["id"]
                                .as_u64()
                                .context("missing message id")?;
                            if id <= after {
                                continue;
                            }
                            after = id;
                        }
                        Some("error") if event["status"] == 401 => {
                            bail!("session expired or revoked")
                        }
                        Some("error") => break,
                        _ => continue,
                    }
                    emit(event);
                }
            }
            emit(json!({"type":"disconnected","retry_in":delay}));
            sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(60);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_origins() {
        assert_eq!(
            origin("openagentry.com").unwrap().as_str(),
            "https://openagentry.com/"
        );
        assert_eq!(
            origin("127.0.0.1:8787").unwrap().as_str(),
            "http://127.0.0.1:8787/"
        );
        for bad in [
            "http://example.org",
            "https://name@example.org",
            "https://example.org/path",
            "file:///",
        ] {
            assert!(origin(bad).is_err());
        }
    }
}
