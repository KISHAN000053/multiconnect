const NATIVE_HOST_NAME = "com.multiconnect.host";
const OFFSCREEN_URL = "offscreen.html";
const MAX_IN_FLIGHT_CHUNKS = 16;
const MAX_PCM_BASE64_LEN = 16384;

let activeTabId = null;
let nativePort = null;
let inFlightChunks = 0;
let lastSeq = -1;

async function ensureOffscreenDocument() {
  const existing = await chrome.runtime.getContexts({
    contextTypes: ["OFFSCREEN_DOCUMENT"],
    documentUrls: [chrome.runtime.getURL(OFFSCREEN_URL)]
  });
  if (existing.length > 0) {
    return;
  }
  await chrome.offscreen.createDocument({
    url: OFFSCREEN_URL,
    reasons: ["USER_MEDIA"],
    justification: "Capture active tab PCM audio for MultiConnect local LAN playback."
  });
}

function connectNativeHost() {
  if (nativePort) {
    return nativePort;
  }
  const port = chrome.runtime.connectNative(NATIVE_HOST_NAME);
  port.onMessage.addListener((msg) => {
    if (msg && msg.type === "ack") {
      inFlightChunks = Math.max(0, inFlightChunks - 1);
    }
  });
  port.onDisconnect.addListener(() => {
    nativePort = null;
    inFlightChunks = 0;
    void stopCapture();
  });
  nativePort = port;
  return port;
}

async function startCapture(tabId) {
  await ensureOffscreenDocument();
  const streamId = await chrome.tabCapture.getMediaStreamId({
    targetTabId: tabId
  });
  connectNativeHost();
  activeTabId = tabId;
  lastSeq = -1;
  inFlightChunks = 0;

  await chrome.runtime.sendMessage({
    target: "offscreen",
    type: "start-capture",
    streamId
  });
  await chrome.action.setBadgeText({ tabId, text: "ON" });
}

async function stopCapture() {
  const prevTabId = activeTabId;
  activeTabId = null;
  inFlightChunks = 0;
  lastSeq = -1;

  try {
    await chrome.runtime.sendMessage({
      target: "offscreen",
      type: "stop-capture"
    });
  } catch {
    // Offscreen document may already be closed.
  }

  if (nativePort) {
    nativePort.disconnect();
    nativePort = null;
  }

  if (prevTabId !== null) {
    await chrome.action.setBadgeText({ tabId: prevTabId, text: "" });
  }
}

// User-gesture entry point required by MV3 tabCapture.
chrome.action.onClicked.addListener(async (tab) => {
  if (!tab || typeof tab.id !== "number") {
    return;
  }
  if (activeTabId === tab.id) {
    await stopCapture();
  } else {
    if (activeTabId !== null) {
      await stopCapture();
    }
    await startCapture(tab.id);
  }
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || message.target !== "background") {
    return false;
  }

  if (message.type === "pcm-chunk") {
    if (!nativePort || activeTabId === null) {
      sendResponse({ accepted: false, backpressure: true });
      return false;
    }

    // Backpressure: drop excess chunks rather than growing unbounded queues.
    if (inFlightChunks >= MAX_IN_FLIGHT_CHUNKS) {
      sendResponse({ accepted: false, backpressure: true });
      return false;
    }

    if (
      typeof message.pcmBase64 !== "string" ||
      message.pcmBase64.length === 0 ||
      message.pcmBase64.length > MAX_PCM_BASE64_LEN ||
      typeof message.seq !== "number" ||
      message.seq <= lastSeq
    ) {
      sendResponse({ accepted: false, backpressure: false });
      return false;
    }

    lastSeq = message.seq;
    inFlightChunks += 1;
    nativePort.postMessage({
      type: "pcm-chunk",
      seq: message.seq,
      timestampUs: message.timestampUs,
      sampleRate: message.sampleRate,
      channels: message.channels,
      frames: message.frames,
      pcmBase64: message.pcmBase64
    });
    sendResponse({ accepted: true, backpressure: inFlightChunks >= MAX_IN_FLIGHT_CHUNKS });
    return false;
  }

  return false;
});
