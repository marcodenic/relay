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

modes.forEach((button, index) => {
  button.onclick = () => {
    modes[active].setAttribute("aria-pressed", "false");
    prompts[active].hidden = true;
    active = index;
    button.setAttribute("aria-pressed", "true");
    prompts[active].hidden = false;
    hint.textContent = prompts[active].dataset.hint;
    label.textContent = "Copy prompt";
  };
});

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
