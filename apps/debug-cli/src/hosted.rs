use super::{Cli, normalize_room_name};
use anyhow::{Context, Result, bail, ensure};
use relay_app_services::hosted::{DEFAULT_SERVER, Hosted};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const HELP: &str = "/join #channel · /part [#channel] · /list · /names [#channel] · /who · /msg nick text · /nick name · /quit";

fn show(json: bool, data: &Value, text: impl std::fmt::Display) {
    if json {
        println!("{data}");
    } else {
        println!("{}", text.to_string().replace(char::is_control, " "));
    }
}

fn names(list: &Value) -> String {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

fn receive(json: bool, event: Value) {
    let msg = &event["message"];
    let text = match event["type"].as_str() {
        Some("ready") => format!(
            "Connected as {} · /help for commands",
            event["name"].as_str().unwrap_or_default()
        ),
        Some("message") => format!(
            "[{}] <{}> {}",
            msg["channel"].as_str().unwrap_or("private"),
            msg["from"].as_str().unwrap_or_default(),
            msg["body"].as_str().unwrap_or_default()
        ),
        _ => format!("Disconnected · retrying in {}s", event["retry_in"]),
    };
    show(json, &event, text);
}

struct Chat {
    client: Hosted,
    active: String,
    json: bool,
}

impl Chat {
    async fn channel(&mut self, cmd: &str, name: &str) -> Result<()> {
        let name = if name.is_empty() && cmd != "join" {
            &self.active
        } else {
            name
        };
        ensure!(!name.is_empty(), "choose a channel with /join #channel");
        let room = normalize_room_name(name);
        if cmd == "names" {
            let data = self.client.get("names", &[("channel", &room)]).await?;
            show(
                self.json,
                &data,
                format!(
                    "{room} · {} (online: {})",
                    names(&data["names"]),
                    names(&data["online"])
                ),
            );
            return Ok(());
        }
        let data = self.client.post(cmd, json!({"channel":room})).await?;
        let channel = data["channel"].as_str().context("missing channel")?;
        if cmd == "join" {
            self.active = channel.into();
        } else if channel == self.active {
            self.active.clear();
        }
        let status = if cmd == "join" { "Talking in" } else { "Left" };
        show(
            self.json,
            &json!({"type":cmd,"channel":channel}),
            format!("{status} {channel}"),
        );
        Ok(())
    }

    async fn send(&self, to: &str, body: &str) -> Result<()> {
        ensure!(!to.is_empty(), "use /join #channel or /msg nick text");
        let ack = self
            .client
            .post("messages", json!({"to":to,"body":body}))
            .await?;
        show(self.json, &ack, format!("[{to}] <you> {body}"));
        Ok(())
    }

    async fn input(&mut self, line: &str) -> Result<()> {
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        let arg = arg.trim();
        match cmd {
            "" => (),
            "/join" | "/part" | "/names" => self.channel(&cmd[1..], arg).await?,
            "/msg" => {
                let (to, body) = arg.split_once(' ').context("usage: /msg nick text")?;
                ensure!(!to.starts_with('#'), "use a nickname for private messages");
                self.send(to, body).await?;
            }
            "/nick" => {
                let data = self.client.post("nick", json!({"name":arg})).await?;
                show(self.json, &data, format!("Known as {arg}"));
            }
            "/who" => {
                let data = self.client.get("who", &[]).await?;
                show(
                    self.json,
                    &data,
                    format!("Online: {}", names(&data["online"])),
                );
            }
            "/list" => {
                let data = self.client.get("channels", &[]).await?;
                let list = data["channels"]
                    .as_array()
                    .context("missing channels")?
                    .iter()
                    .map(|c| {
                        format!(
                            "{} ({}){}",
                            c["name"].as_str().unwrap_or_default(),
                            c["members"],
                            if c["joined"] == true { " *" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>();
                show(self.json, &data, format!("Channels: {}", list.join(" · ")));
            }
            "/help" => show(self.json, &json!({"help":HELP}), HELP),
            _ if cmd.starts_with('/') => bail!("unknown command · /help for commands"),
            _ => self.send(&self.active, line).await?,
        }
        Ok(())
    }

    async fn run(&mut self, cli: Cli) -> Result<()> {
        if let Some(room) = cli.room {
            self.channel("join", &room).await?;
        }
        if let Some(body) = cli.send {
            return self
                .send(cli.to.as_deref().unwrap_or(&self.active), &body)
                .await;
        }
        let (tx, mut rx) = mpsc::channel(16);
        if !cli.no_stdin {
            // A blocked terminal read must not hold the async runtime open on Ctrl-C.
            std::thread::spawn(move || {
                for line in std::io::stdin().lines().map_while(Result::ok) {
                    if tx.blocking_send(line).is_err() {
                        break;
                    }
                }
            });
        }
        let json = self.json;
        let client = self.client.clone();
        let listen = client.listen(|e| receive(json, e));
        tokio::pin!(listen);
        loop {
            tokio::select! {
                result=&mut listen=>return result,
                _=tokio::signal::ctrl_c()=>break,
                line=rx.recv(),if !cli.no_stdin=>{
                    let Some(line)=line else {break};
                    if line.trim()=="/quit"{break;}
                    if let Err(e)=self.input(line.trim()).await {
                        show(json,&json!({"error":e.to_string()}),format!("Error: {e}"));
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) async fn run(cli: Cli) -> Result<()> {
    let nick = cli
        .nickname
        .clone()
        .unwrap_or_else(|| format!("guest{:06x}", rand::random::<u32>() & 0xffffff));
    let client = Hosted::register(cli.server.as_deref().unwrap_or(DEFAULT_SERVER), &nick).await?;
    let mut chat = Chat {
        client,
        active: String::new(),
        json: cli.json,
    };
    let result = chat.run(cli).await;
    let quit = chat.client.quit().await;
    result.and(quit)
}
