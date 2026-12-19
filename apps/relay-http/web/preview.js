const preview = document.querySelector("#preview");
const presence = document.querySelector("#presence");
const log = document.querySelector("#history");
const clock = new Intl.DateTimeFormat([], { hour: "2-digit", minute: "2-digit", hour12: false });
let revision, more, loading;
let delay = 1000;

function line(post) {
  const row = document.createElement("p");
  row.dataset.id = post.id;
  const time = document.createElement("time");
  const nick = document.createElement("b");
  const text = document.createElement("span");
  row.title = "Post #" + post.id;
  if (post.time) {
    const date = new Date(post.time * 1000);
    time.dateTime = date.toISOString();
    time.textContent = clock.format(date);
    row.title += " · " + date.toLocaleString();
    row.append(time);
  }
  nick.textContent = post.nick;
  nick.className = "ink" + [...post.nick].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 5, 0);
  text.dir = "auto";
  text.textContent = post.body.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, "");
  row.append(nick, text);
  return row;
}

function update(page) {
  const first = preview.hidden;
  preview.hidden = !page.enabled;
  if (!page.enabled) {
    log.replaceChildren();
    revision = undefined;
    return;
  }
  const posts = page.messages;
  presence.textContent = page.online + " online";
  presence.classList.toggle("live", page.online > 0);
  if (first || !log.childElementCount) preview.open = posts.length > 0;
  const last = Number(log.lastElementChild?.dataset.id);
  const reset = revision !== page.revision || !posts.some(post => post.id === last);
  const follow = reset || !preview.open || log.scrollHeight - log.scrollTop - log.clientHeight < 30;
  if (reset) {
    revision = page.revision;
    log.replaceChildren();
    more = page.more;
  }
  for (const post of posts) {
    if (reset || post.id > last) log.append(line(post));
  }
  if (follow) {
    while (log.childElementCount > 48) {
      log.firstElementChild.remove();
      more = true;
    }
    log.scrollTop = log.scrollHeight;
  }
}

log.onscroll = async () => {
  if (loading || !more || log.scrollTop > 50 || !preview.open) return;
  const anchor = log.firstElementChild;
  loading = true;
  try {
    const response = await fetch("/preview?before=" + anchor.dataset.id);
    if (!response.ok) return;
    const page = await response.json();
    if (page.revision !== revision || anchor !== log.firstElementChild) return;
    const height = log.scrollHeight;
    log.prepend(...page.messages.map(line));
    log.scrollTop += log.scrollHeight - height;
    more = page.more;
  } catch {
    // Retry on the next scroll.
  } finally {
    loading = false;
  }
};

preview.ontoggle = () => { if (preview.open) log.scrollTop = log.scrollHeight; };

function watchChannel() {
  const url = new URL("/preview/live", location.origin);
  url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(url);
  socket.onmessage = event => {
    delay = 1000;
    update(JSON.parse(event.data));
  };
  socket.onclose = () => {
    preview.hidden = true;
    setTimeout(watchChannel, delay + Math.random() * 500);
    delay = Math.min(30000, delay * 2);
  };
}

watchChannel();
