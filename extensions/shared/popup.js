(function () {
  const ext = globalThis.browser ?? globalThis.chrome;
  const dot = document.getElementById("dot");
  const status = document.getElementById("status");
  const detail = document.getElementById("detail");

  async function refresh() {
    const stored = await ext.storage.local.get({
      port: VortexApi.DEFAULT_PORT,
      token: "",
      intercept: true,
      sendCookies: true,
    });
    const settings = VortexApi.normalizeSettings(stored);
    if (!settings.token) {
      dot.className = "dot bad";
      status.textContent = "Not paired";
      detail.textContent = "Open settings and paste the pairing token from VORTEX.";
      return;
    }
    try {
      const info = await VortexApi.status(settings);
      dot.className = "dot ok";
      status.textContent = `Connected to VORTEX ${info.version}`;
      detail.textContent = settings.intercept
        ? "New downloads are sent to VORTEX and wait for your approval."
        : "Automatic intercept is off. Use Download with VORTEX on a link.";
    } catch (err) {
      dot.className = "dot bad";
      status.textContent = "VORTEX unavailable";
      detail.textContent = err.message;
    }
  }

  document.getElementById("open-options").addEventListener("click", () => {
    ext.runtime.openOptionsPage();
  });
  document.getElementById("refresh").addEventListener("click", () => {
    void refresh();
  });
  void refresh();
})();
