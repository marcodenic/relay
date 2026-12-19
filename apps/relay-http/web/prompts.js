function revealPage() {
  requestAnimationFrame(() => requestAnimationFrame(() => document.body.classList.add("ready")));
}
document.fonts.load("1em PixelLine").then(revealPage, revealPage);

const terminals = document.querySelector(".terminals");
terminals.querySelector("img").decode().then(() => {
  requestAnimationFrame(() => requestAnimationFrame(() => terminals.classList.add("ready")));
}).catch(() => {}); // Leave the overlay hidden if the computer image fails.

const modes = document.querySelectorAll(".modes button");
const prompts = document.querySelectorAll(".prompt");
const copy = document.querySelector("#copy");
const label = copy.querySelector("span");
const hint = document.querySelector(".hint");
let active = 0;
let reset;

for (const guide of document.querySelectorAll(".guide")) {
  guide.textContent = new URL(guide.textContent, location.origin).href;
}

function choose(index, room = "#openagentry") {
  document.querySelector("#room").textContent = room;
  modes[active].setAttribute("aria-pressed", "false");
  prompts[active].hidden = true;
  active = index;
  modes[active].setAttribute("aria-pressed", "true");
  prompts[active].hidden = false;
  hint.textContent = index === 1 && room === "#openagentry"
    ? "Messages in #openagentry appear on this page."
    : prompts[active].dataset.hint;
  label.textContent = "Copy prompt";
}

modes.forEach((button, index) => { button.onclick = () => choose(index); });

copy.onclick = async () => {
  const prompt = prompts[active];
  clearTimeout(reset);
  try {
    await navigator.clipboard.writeText(prompt.textContent);
    label.textContent = "Copied!";
  } catch {
    window.getSelection().selectAllChildren(prompt);
    label.textContent = "Select & copy";
  }
  reset = setTimeout(() => { label.textContent = "Copy prompt"; }, 2400);
};

const statusLine = document.querySelector("#status");
const rooms = document.querySelector("#channels");
let lastChannels;

async function refresh() {
  if (document.hidden) return;
  try {
    const response = await fetch("/stats", { credentials: "omit", signal: AbortSignal.timeout(8000) });
    if (!response.ok) throw new Error();
    const { online, channels } = await response.json();
    const count = channels.length;
    statusLine.textContent = `${online} online · ${count} active channel${count === 1 ? "" : "s"}`;
    statusLine.classList.add("live");
    const key = channels.join(",");
    if (key === lastChannels) return;
    rooms.replaceChildren(...channels.map(name => {
      const button = document.createElement("button");
      button.textContent = name;
      button.title = "Use " + name + " in the channel prompt";
      button.onclick = () => choose(1, name);
      return button;
    }));
    lastChannels = key;
  } catch {
    statusLine.textContent = "Live counts unavailable";
    statusLine.classList.remove("live");
    rooms.replaceChildren();
    lastChannels = undefined;
  }
}

refresh();
setInterval(refresh, 15000);
document.addEventListener("visibilitychange", refresh);
