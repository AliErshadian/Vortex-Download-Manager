/* Intercepts browser downloads and link actions, then hands them to VORTEX. */
(function () {
  const ext = globalThis.browser ?? globalThis.chrome;
  const MENU_ID = "vortex-download-link";
  const restored = new Set();

  function storageGet(defaults) {
    return ext.storage.local.get(defaults);
  }

  async function loadSettings() {
    const stored = await storageGet({
      port: VortexApi.DEFAULT_PORT,
      token: "",
      intercept: true,
      sendCookies: true,
    });
    return VortexApi.normalizeSettings(stored);
  }

  async function cookiesFor(url, enabled) {
    if (!enabled || !ext.cookies?.getAll) return "";
    try {
      const cookies = await ext.cookies.getAll({ url });
      return VortexPolicy.cookieHeader(cookies);
    } catch {
      return "";
    }
  }

  function notify(title, message) {
    if (!ext.notifications?.create) return;
    const id = `vortex-${Date.now()}`;
    ext.notifications.create(id, {
      type: "basic",
      iconUrl: ext.runtime.getURL("icons/icon128.png"),
      title,
      message,
    });
  }

  async function restoreBrowserDownload(url, filename) {
    if (!url || restored.has(url)) return;
    restored.add(url);
    try {
      await ext.downloads.download({
        url,
        filename: filename || undefined,
        conflictAction: "uniquify",
      });
    } catch {
      // The user can retry from the original page.
    }
  }

  async function handOff({ url, filename, referer, restoreOnFailure }) {
    const settings = await loadSettings();
    if (!settings.token) {
      throw Object.assign(new Error("Pair the extension with VORTEX first."), { code: "unpaired" });
    }
    await VortexApi.status(settings);
    const cookies = await cookiesFor(url, settings.sendCookies);
    const result = await VortexApi.sendDownload(settings, { url, filename, referer, cookies });
    if (result.status === 202) {
      notify("Confirm in VORTEX", "A browser download is waiting for your approval.");
    } else {
      notify("Sent to VORTEX", filename || url);
    }
    return result;
  }

  async function onCreated(item) {
    if (item?.url && restored.has(item.url)) {
      restored.delete(item.url);
      return;
    }
    const settings = await loadSettings();
    if (!settings.intercept || !settings.token) return;
    const reason = VortexPolicy.skipReason(item);
    if (reason) return;

    const url = item.finalUrl || item.url;
    const filename = VortexPolicy.basename(item.filename) || VortexPolicy.basename(new URL(url).pathname);
    try {
      await VortexApi.status(settings);
    } catch {
      return;
    }

    try {
      await ext.downloads.cancel(item.id);
      await ext.downloads.erase({ id: item.id });
    } catch {
      // Continue: VORTEX can still take the link if the cancel raced.
    }

    try {
      await handOff({
        url,
        filename,
        referer: item.referrer,
        restoreOnFailure: true,
      });
    } catch (err) {
      notify("VORTEX could not take this download", err.message || "The browser download was restored.");
      await restoreBrowserDownload(url, VortexPolicy.basename(item.filename));
    }
  }

  async function onMenu(info) {
    if (info.menuItemId !== MENU_ID || !info.linkUrl) return;
    if (VortexPolicy.skipReason({ url: info.linkUrl })) {
      notify("VORTEX skipped this link", "Only ordinary http and https files can be sent.");
      return;
    }
    try {
      await handOff({
        url: info.linkUrl,
        filename: "",
        referer: info.pageUrl,
        restoreOnFailure: false,
      });
    } catch (err) {
      notify("VORTEX could not take this link", err.message || "Check pairing in the extension settings.");
    }
  }

  function ensureMenu() {
    if (!ext.contextMenus?.create) return;
    ext.contextMenus.removeAll(() => {
      ext.contextMenus.create({
        id: MENU_ID,
        title: "Download with VORTEX",
        contexts: ["link"],
      });
    });
  }

  ext.runtime.onInstalled.addListener(ensureMenu);
  ext.runtime.onStartup?.addListener(ensureMenu);
  ext.downloads.onCreated.addListener((item) => {
    void onCreated(item);
  });
  ext.contextMenus?.onClicked.addListener((info) => {
    void onMenu(info);
  });
  ensureMenu();
})();
