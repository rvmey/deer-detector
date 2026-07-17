import { initLiveView } from "./live-view";
import { initSettingsView } from "./settings-view";
import { initTestView } from "./test-view";

function showSection(name: string): void {
  document.querySelectorAll<HTMLElement>("[data-section]").forEach((el) => {
    el.hidden = el.dataset.section !== name;
  });
  document.querySelectorAll<HTMLElement>("[data-nav]").forEach((el) => {
    el.classList.toggle("active", el.dataset.nav === name);
  });
}

window.addEventListener("DOMContentLoaded", () => {
  const liveRoot = document.querySelector<HTMLElement>('[data-section="live"]');
  const testRoot = document.querySelector<HTMLElement>('[data-section="test"]');
  const settingsRoot = document.querySelector<HTMLElement>('[data-section="settings"]');

  if (liveRoot) initLiveView(liveRoot);
  if (testRoot) initTestView(testRoot);
  if (settingsRoot) initSettingsView(settingsRoot);

  document.querySelectorAll<HTMLElement>("[data-nav]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const target = btn.getAttribute("data-nav");
      if (target) showSection(target);
    });
  });

  showSection("live");
});
