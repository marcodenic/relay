// Temporary type specimen, available only at /?fonts. Geist 1.10.0, SIL OFL.
const css = document.createElement("link");
css.rel = "stylesheet";
css.href = "/fonts.css";
document.head.append(css);

const panel = document.createElement("details");
panel.id = "fonts";
panel.open = true;
panel.innerHTML = `
  <summary>Try Geist</summary>
  <label>Apply to <select id="scope">
    <option value="h1,.wordmark">Title &amp; logo</option>
    <option value="h1">Title</option>
    <option value=".wordmark">Logo</option>
    <option value=".prompt">Prompts</option>
    <option value="#history">Channel</option>
    <option value="header,main">Whole page</option>
  </select></label>
  <label>Family <select id="family">
    <option value="Pixel">Geist Pixel</option>
    <option value="Sans">Geist Sans</option>
    <option value="Mono">Geist Mono</option>
    <option value="SerifTrial">Geist Serif</option>
    <option value="">Original</option>
  </select></label>
  <label>Style <select id="style"></select></label>
  <label>Weight <input id="weight" type="range" min="100" max="900" value="700" step="50"></label>
  <label>Tracking <input id="spacing" type="range" min="-8" max="10" value="-3"></label>
  <details><summary>Stylistic sets</summary><div></div></details>`;
document.body.append(panel);
const [scope, family, style] = panel.querySelectorAll("select");
const [weight, spacing] = panel.querySelectorAll("input");
const features = panel.querySelector("div");

function configure() {
  const pixel = family.value === "Pixel";
  const serif = family.value === "SerifTrial";
  const mono = family.value === "Mono";
  const styles = pixel ? { Square:1, Circle:20, Grid:40, Triangle:60, Line:80 }
    : serif ? { Regular:0, Square:25, Triangle:50, Heart:100 }
    : { Regular:0, Italic:1 };
  style.replaceChildren(...Object.entries(styles).map(([name, value]) => new Option(name, value)));
  style.parentElement.hidden = spacing.parentElement.hidden = !family.value;
  weight.parentElement.hidden = pixel || serif || !family.value;
  features.parentElement.hidden = !family.value;
  const sets = serif ? ["Alternate a k R", "Square dots", "Triangle dots", "Heart dots", "Round letters"]
    : ["No tail a", "Alternate a", "Alternate l", "Alternate R", mono ? "" : "Alternate I", "Alternate G",
      pixel ? "" : "Alternate arrows", pixel ? "" : "Rounded dot", mono ? "Unslashed zero" : "Alternate numbers",
      pixel ? "" : "Alternate brackets", pixel ? "" : mono ? "Coding ligatures" : "Brand styles"];
  features.replaceChildren();
  sets.forEach((name, i) => {
    if (!name) return;
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = "checkbox";
    input.value = '"ss' + String(i + 1).padStart(2, "0") + '"';
    label.append(input, name);
    features.append(label);
  });
}

function apply() {
  document.querySelectorAll(".trial").forEach(el => el.classList.remove("trial"));
  if (!family.value) return;
  const root = document.documentElement.style;
  const variable = !weight.parentElement.hidden;
  root.setProperty("--face", family.value);
  root.setProperty("--axis", variable ? '"wght" ' + weight.value : '"ELSH" ' + style.value);
  root.setProperty("--slant", variable && style.value === "1" ? "italic" : "normal");
  root.setProperty("--spacing", spacing.value / 100 + "em");
  root.setProperty("--features", [...features.querySelectorAll(":checked")].map(el => el.value).join(",") || "normal");
  document.querySelectorAll(scope.value).forEach(el => el.classList.add("trial"));
}
panel.oninput = event => {
  if (event.target === family) configure();
  apply();
};
configure();
apply();
