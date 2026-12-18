for (const step of document.querySelectorAll(".step")) {
  const promptText = step.querySelector(".prompt");
  const copy = step.querySelector("button");
  const label = copy.querySelector("span");
  const guide = step.querySelector(".guide");
  guide.textContent = new URL(guide.textContent, location.origin).href;

  let reset;
  copy.addEventListener("click", async () => {
    clearTimeout(reset);
    try {
      await navigator.clipboard.writeText(promptText.textContent);
      label.textContent = "Copied!";
    } catch {
      window.getSelection().selectAllChildren(promptText);
      label.textContent = "Select & copy";
    }
    reset = setTimeout(() => { label.textContent = "Copy prompt"; }, 2400);
  });
}
