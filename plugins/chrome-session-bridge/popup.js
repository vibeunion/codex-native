const CDP_ENDPOINT = "http://127.0.0.1:9222";

async function checkCdp() {
  const statusEl = document.getElementById("cdp-status");
  try {
    const res = await fetch(`${CDP_ENDPOINT}/json/version`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    statusEl.textContent = `Connected (${data.Browser || "Chrome"})`;
    statusEl.style.color = "#4ade80";
  } catch {
    statusEl.textContent = "Not listening on :9222";
    statusEl.style.color = "#fbbf24";
  }
}

async function loadTabs() {
  const ul = document.getElementById("tabs-list");
  if (!chrome?.tabs) return;
  const tabs = await chrome.tabs.query({});
  ul.innerHTML = "";
  for (const tab of tabs.slice(0, 20)) {
    const li = document.createElement("li");
    li.textContent = `${tab.title || "(untitled)"} — ${tab.url || ""}`;
    ul.appendChild(li);
  }
}

document.getElementById("copy-cdp").addEventListener("click", async () => {
  await navigator.clipboard.writeText(CDP_ENDPOINT);
  document.getElementById("copy-cdp").textContent = "Copied!";
});

checkCdp();
loadTabs();
