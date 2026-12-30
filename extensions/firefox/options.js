(function () {
  const ext = globalThis.browser ?? globalThis.chrome;
  const port = document.getElementById("port");
  const token = document.getElementById("token");
  const intercept = document.getElementById("intercept");
  const sendCookies = document.getElementById("sendCookies");
  const msg = document.getElementById("msg");

  function show(text, ok) {
    msg.textContent = text;
    msg.className = `msg ${ok ? "ok" : "bad"}`;
  }

  function readForm() {
    return VortexApi.normalizeSettings({
      port: Number(port.value),
      token: token.value,
      intercept: intercept.checked,
      sendCookies: sendCookies.checked,
    });
  }

  async function load() {
    const stored = await ext.storage.local.get({
      port: VortexApi.DEFAULT_PORT,
      token: "",
      intercept: true,
      sendCookies: true,
    });
    const settings = VortexApi.normalizeSettings(stored);
    port.value = String(settings.port);
    token.value = settings.token;
    intercept.checked = settings.intercept;
    sendCookies.checked = settings.sendCookies;
  }

  async function save() {
    const settings = readForm();
    await ext.storage.local.set(settings);
    show("Settings saved.", true);
    return settings;
  }

  document.getElementById("save").addEventListener("click", () => {
    void save();
  });

  document.getElementById("test").addEventListener("click", () => {
    void (async () => {
      try {
        const settings = await save();
        const info = await VortexApi.status(settings);
        show(`Connected to VORTEX ${info.version}.`, true);
      } catch (err) {
        show(err.message, false);
      }
    })();
  });

  document.getElementById("grant-cookies").addEventListener("click", () => {
    void (async () => {
      try {
        const granted = await ext.permissions.request({
          origins: ["http://*/*", "https://*/*"],
        });
        show(
          granted
            ? "Cookie access granted for download sites."
            : "Cookie access was not granted. Links can still be sent without cookies.",
          granted,
        );
      } catch (err) {
        show(err.message || "This browser refused the permission request.", false);
      }
    })();
  });

  void load();
})();
