const TARGET_SAMPLE_RATE = 48000;
const CHANNELS = 2;
const CHUNK_FRAMES = 480; // 10 ms at 48 kHz
const MAX_LOCAL_QUEUE = 8;

let mediaStream = null;
let audioContext = null;
let sourceNode = null;
let processorNode = null;
let muteGainNode = null;

let seqCounter = 0;
let lastTimestampUs = 0;
let sampleBuffer = [];
let pendingChunks = [];
let flushing = false;

function nextMonotonicTimestampUs() {
  const nowUs = Math.floor(performance.now() * 1000);
  lastTimestampUs = Math.max(lastTimestampUs + 1, nowUs);
  return lastTimestampUs;
}

function encodeFloat32ToBase64(samples) {
  const f32 = new Float32Array(samples);
  const bytes = new Uint8Array(f32.buffer);
  let binary = "";
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

async function flushQueue() {
  if (flushing) {
    return;
  }
  flushing = true;
  try {
    while (pendingChunks.length > 0) {
      const chunk = pendingChunks.shift();
      const response = await chrome.runtime.sendMessage({
        target: "background",
        ...chunk
      });
      if (response && response.backpressure) {
        // Drop remaining stale queued chunks under backpressure to keep latency bounded.
        pendingChunks.length = 0;
        break;
      }
    }
  } catch {
    pendingChunks.length = 0;
  } finally {
    flushing = false;
  }
}

function enqueuePcmSamples(left, right) {
  const frameLen = left.length;
  for (let i = 0; i < frameLen; i += 1) {
    sampleBuffer.push(left[i], right[i]);
  }

  const samplesPerChunk = CHUNK_FRAMES * CHANNELS;
  while (sampleBuffer.length >= samplesPerChunk) {
    const chunkSamples = sampleBuffer.slice(0, samplesPerChunk);
    sampleBuffer = sampleBuffer.slice(samplesPerChunk);

    if (pendingChunks.length >= MAX_LOCAL_QUEUE) {
      pendingChunks.shift();
    }

    pendingChunks.push({
      type: "pcm-chunk",
      seq: seqCounter,
      timestampUs: nextMonotonicTimestampUs(),
      sampleRate: audioContext ? audioContext.sampleRate : TARGET_SAMPLE_RATE,
      channels: CHANNELS,
      frames: CHUNK_FRAMES,
      pcmBase64: encodeFloat32ToBase64(chunkSamples)
    });
    seqCounter += 1;
  }

  if (pendingChunks.length > 0) {
    void flushQueue();
  }
}

async function startCapture(streamId) {
  await stopCapture();

  mediaStream = await navigator.mediaDevices.getUserMedia({
    audio: {
      mandatory: {
        chromeMediaSource: "tab",
        chromeMediaSourceId: streamId
      }
    },
    video: false
  });

  audioContext = new AudioContext({ sampleRate: TARGET_SAMPLE_RATE });
  sourceNode = audioContext.createMediaStreamSource(mediaStream);
  processorNode = audioContext.createScriptProcessor(1024, CHANNELS, CHANNELS);
  muteGainNode = audioContext.createGain();

  // Suppress original-tab local audio playback while retaining captured PCM.
  muteGainNode.gain.value = 0;

  processorNode.onaudioprocess = (event) => {
    const input = event.inputBuffer;
    const left = input.getChannelData(0);
    const right = input.numberOfChannels > 1 ? input.getChannelData(1) : left;
    enqueuePcmSamples(left, right);
  };

  sourceNode.connect(processorNode);
  processorNode.connect(muteGainNode);
  muteGainNode.connect(audioContext.destination);
}

async function stopCapture() {
  sampleBuffer = [];
  pendingChunks = [];
  seqCounter = 0;
  lastTimestampUs = 0;

  if (processorNode) {
    processorNode.onaudioprocess = null;
    processorNode.disconnect();
    processorNode = null;
  }
  if (muteGainNode) {
    muteGainNode.disconnect();
    muteGainNode = null;
  }
  if (sourceNode) {
    sourceNode.disconnect();
    sourceNode = null;
  }
  if (mediaStream) {
    for (const track of mediaStream.getTracks()) {
      track.stop();
    }
    mediaStream = null;
  }
  if (audioContext) {
    await audioContext.close();
    audioContext = null;
  }
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || message.target !== "offscreen") {
    return false;
  }
  if (message.type === "start-capture") {
    void startCapture(message.streamId).then(() => sendResponse({ ok: true }));
    return true;
  }
  if (message.type === "stop-capture") {
    void stopCapture().then(() => sendResponse({ ok: true }));
    return true;
  }
  return false;
});
