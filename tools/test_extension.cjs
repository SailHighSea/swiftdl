// Exercise connection selection and browser fallback without a running browser.
const fs = require("fs"), vm = require("vm"), assert = require("assert");
const event = () => ({ addListener() {} });
const store = {};
let native = async () => ({ ok: true, version: "1" });
let download = async () => 1;
const chrome = {
  storage: {
    sync: { get: async (defaults) => defaults },
    local: { get: async (key) => ({ [key]: store[key] }), set: async (value) => Object.assign(store, value) },
    session: { get: async () => ({}), set: async () => {}, remove: async () => {} },
  },
  runtime: { sendNativeMessage: (...args) => native(...args), onInstalled: event(), onStartup: event(), onMessage: event() },
  tabs: { onCreated: event(), onUpdated: event(), onRemoved: event() },
  downloads: { onDeterminingFilename: event(), onCreated: event(), download: (...args) => download(...args) },
  webRequest: new Proxy({}, { get: event }),
  contextMenus: { onClicked: event() },
  action: { setBadgeBackgroundColor() {}, setBadgeText() {} },
  cookies: { getAll: async () => [] },
};
let fetchHandler = async () => ({ ok: true, json: async () => ({ result: { version: "2" } }) });
const context = vm.createContext({
  chrome, console, navigator: { userAgent: "test" }, URL,
  setTimeout: (fn, ms) => ms === 800 ? setTimeout(fn, 0) : 0,
  clearTimeout() {},
  fetch: (...args) => fetchHandler(...args),
});
vm.runInContext(fs.readFileSync("extension/background.js", "utf8"), context);
(async () => {
  assert.equal((await vm.runInContext("ping()", context)).via, "helper");
  store.api = { port: 6800, secret: "test" };
  native = async () => ({ ok: false, error: "helper unavailable" });
  assert.equal((await vm.runInContext("ping()", context)).via, "port");

  // Port returning non-JSON / HTTP error must not look like success.
  fetchHandler = async () => ({ ok: false, json: async () => null });
  native = async () => ({ ok: true, version: "1" });
  await vm.runInContext('handOver({id:3,url:"https://example.test/small.txt"})', context);
  assert.equal(store.lastHandoff.status, "helper");

  // Port succeeding records accepted.
  fetchHandler = async () => ({ ok: true, json: async () => ({ result: "OK" }) });
  await vm.runInContext('handOver({id:4,url:"https://example.test/accepted.zip"})', context);
  assert.equal(store.lastHandoff.status, "accepted");

  // A project with an official mirror list gets its own link, not the mirror's.
  for (const [url, want] of [["https://download.documentfoundation.org/a.iso", "https://download.documentfoundation.org/a.iso"], ["https://example.test/a.iso", "https://mirror.test/a.iso"]]) {
    assert.equal(vm.runInContext(`downloadUrl({url:"${url}",finalUrl:"https://mirror.test/a.iso"})`, context), want);
  }

  delete store.api;
  native = async () => { throw Error("host unavailable"); };
  await vm.runInContext('handOver({id:1,url:"https://example.test/file"})', context);
  assert.equal(store.lastHandoff.status, "browser");
  download = async () => { throw Error("browser failed"); };
  await vm.runInContext('handOver({id:2,url:"https://example.test/file2"})', context);
  assert.equal(store.lastHandoff.status, "failed");
  // Only a link the user sent by hand skips the app's ignored file types.
  const sent = [];
  native = async (_host, message) => { sent.push(message); return { ok: true }; };
  await vm.runInContext('sendToApp({url:"https://example.test/a.pdf", explicit:true})', context);
  await vm.runInContext('handOver({id:5,url:"https://example.test/a.pdf"})', context);
  assert.deepEqual(sent.map((m) => !!m.explicit), [true, false]);
  // A Firefox add-on is left to Firefox, which installs it.
  const response = (type) => `fileResponse({requestId:"9",method:"GET",statusCode:200,url:"https://example.test/a",responseHeaders:[{name:"Content-Type",value:"${type}"},{name:"Content-Disposition",value:"inline; filename=swiftdl-firefox.xpi"}]})`;
  assert.equal((await vm.runInContext(response("application/x-xpinstall"), context)).cancel, undefined);
  assert.equal((await vm.runInContext(response("application/zip"), context)).cancel, true);
  // Falling back to the browser keeps the file's name.
  let asked;
  native = async () => { throw Error("host unavailable"); };
  download = async (options) => { asked = options; return 1; };
  await vm.runInContext('handOver({id:6,url:"https://example.test/187c3fed",filename:"C:\\\\dl\\\\setup.exe"})', context);
  assert.equal(asked.filename, "setup.exe");
  console.log("Extension connection and fallback checks passed");
})().catch((e) => { console.error(e); process.exitCode = 1; });
