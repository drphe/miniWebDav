const picture = document.querySelector('#picture');
const context = picture.getContext('2d', {alpha: false});
const stage = document.querySelector('main');
const surface = document.querySelector('#surface');
const pointer = document.querySelector('#pointer');
const status = document.querySelector('#status');
const sound = document.querySelector('#sound');
const full = document.querySelector('#full');
const fit = document.querySelector('#fit');
const actions = document.querySelector('.actions');
const viewOptions = document.querySelector('#view-options');
const fullControls = document.querySelector('#full-controls');
const fullSettings = document.querySelector('#full-settings');
const fullOptions = document.querySelector('#full-options');
const nativeVideo = document.querySelector('#native-video');
const AudioPlayer = window.AudioContext || window.webkitAudioContext;
const connection = new AbortController();
let audio;
let muted = true;
let nextSound = 0;
let nextFrame;
let decoding = false;
let generation = 0;
let position;
let manualRotation;
let nativeFullscreen = false;
let videoFullscreen = false;
let videoCanvas;
let videoStream;
let videoAudio;
let requestedOrientation;
let attempt;

const lost = qrSession(document.querySelector('#disconnect'), () => {
  connection.abort();
  clearPicture();
  status.hidden = true;
  actions.hidden = true;
  fullControls.hidden = true;
  stopNativeVideo();
  audio?.close().catch(() => {});
});

function aspectOrientation(width, height) {
  if (width > height * 1.05) return 'landscape';
  if (height > width * 1.05) return 'portrait';
  return undefined;
}

function displayRotation() {
  if (manualRotation !== undefined) return manualRotation;
  if (picture.hidden || !document.body.classList.contains('immersive')) return 0;
  const frame = aspectOrientation(picture.width, picture.height);
  const viewport = aspectOrientation(stage.clientWidth, stage.clientHeight);
  return frame && viewport && frame !== viewport ? 90 : 0;
}

function layout() {
  const rotation = displayRotation();
  const sideways = rotation % 180 !== 0;
  let width = sideways ? stage.clientHeight : stage.clientWidth;
  let height = sideways ? stage.clientWidth : stage.clientHeight;
  if (fit.value !== 'stretch') {
    const scale = fit.value === 'cover'
      ? Math.max(width / picture.width, height / picture.height)
      : Math.min(width / picture.width, height / picture.height);
    width = picture.width * scale;
    height = picture.height * scale;
  }
  surface.style.width = `${width}px`;
  surface.style.height = `${height}px`;
  surface.style.transform = `translate(-50%, -50%) rotate(${rotation}deg)`;
}

function showFullOptions(open) {
  fullOptions.hidden = !open;
  fullSettings.setAttribute('aria-expanded', String(open));
}

function setImmersive(enabled) {
  if (enabled === document.body.classList.contains('immersive')) return;
  document.body.classList.toggle('immersive', enabled);
  fullControls.hidden = !enabled || connection.signal.aborted;
  showFullOptions(false);
  if (enabled) {
    fullOptions.prepend(viewOptions);
    fullSettings.focus({preventScroll: true});
  } else {
    full.before(viewOptions);
    if (!connection.signal.aborted) full.focus({preventScroll: true});
  }
  layout();
}

function fullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement;
}

function fullscreenRequest() {
  const root = document.documentElement;
  if (document.fullscreenEnabled && root.requestFullscreen) return () => root.requestFullscreen();
  if (document.webkitFullscreenEnabled && root.webkitRequestFullscreen) return () => root.webkitRequestFullscreen();
  return undefined;
}

function lockToImage() {
  if (picture.hidden || !fullscreenElement() || !screen.orientation?.lock || !matchMedia('(pointer: coarse)').matches) return;
  const sideways = (manualRotation ?? 0) % 180 !== 0;
  const target = sideways ? aspectOrientation(picture.height, picture.width) : aspectOrientation(picture.width, picture.height);
  if (!target || target === requestedOrientation) return;
  requestedOrientation = target;
  try { screen.orientation.lock(target).catch(() => {}); }
  catch { /* Layout rotates the image if the device orientation stays locked. */ }
}

function releaseOrientation() {
  if (!requestedOrientation) return;
  requestedOrientation = undefined;
  try { screen.orientation.unlock?.(); }
  catch { /* Some fullscreen implementations manage orientation automatically. */ }
}

full.addEventListener('click', async () => {
  setImmersive(true);
  const request = fullscreenRequest();
  if (request) {
    try {
      await request();
      if (fullscreenElement()) {
        nativeFullscreen = true;
        lockToImage();
        return;
      }
    } catch { /* The in-page viewer still fills the available viewport. */ }
  }
  enterNativeVideo();
});

async function exitFullscreen() {
  if (nativeVideo.webkitDisplayingFullscreen) nativeVideo.webkitExitFullscreen?.();
  nativeVideo.muted = true;
  videoFullscreen = false;
  if (fullscreenElement()) {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.webkitExitFullscreen();
    }
    catch { return; }
  }
  releaseOrientation();
  setImmersive(false);
}

document.querySelector('#exit-full').addEventListener('click', exitFullscreen);
fullSettings.addEventListener('click', () => showFullOptions(fullOptions.hidden));
document.addEventListener('pointerdown', event => {
  if (!fullOptions.hidden && !fullControls.contains(event.target)) showFullOptions(false);
});
document.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || !document.body.classList.contains('immersive')) return;
  if (!fullOptions.hidden) {
    event.preventDefault();
    showFullOptions(false);
    fullSettings.focus({preventScroll: true});
  } else if (!fullscreenElement()) {
    void exitFullscreen();
  }
});

function syncFullscreen() {
  if (fullscreenElement()) {
    nativeFullscreen = true;
    setImmersive(true);
    lockToImage();
  } else if (nativeFullscreen) {
    nativeFullscreen = false;
    releaseOrientation();
    setImmersive(false);
  }
  layout();
}
document.addEventListener('fullscreenchange', syncFullscreen);
document.addEventListener('webkitfullscreenchange', syncFullscreen);
document.querySelector('#rotate').addEventListener('click', () => {
  manualRotation = ((manualRotation ?? 0) + 90) % 360;
  layout();
});
fit.addEventListener('change', layout);
window.addEventListener('resize', layout);
if (window.ResizeObserver) new ResizeObserver(layout).observe(stage);
layout();

function prepareNativeVideo() {
  if (videoStream || fullscreenRequest() || typeof nativeVideo.webkitEnterFullscreen !== 'function') return;
  if (typeof picture.captureStream !== 'function') return;
  try {
    videoCanvas = document.createElement('canvas');
    paintNativeVideo();
    videoStream = videoCanvas.captureStream(20);
    nativeVideo.srcObject = videoStream;
    nativeVideo.hidden = false;
    attachNativeAudio();
    paintNativeVideo();
    nativeVideo.play().catch(() => {});
  } catch { stopNativeVideo(); }
}

function paintNativeVideo() {
  if (!videoCanvas) return;
  // The native video player uses the video's own aspect ratio rather than the page layout.
  const turn = manualRotation ?? 0;
  const sideways = turn % 180 !== 0;
  const width = sideways ? picture.height : picture.width;
  const height = sideways ? picture.width : picture.height;
  if (videoCanvas.width !== width) videoCanvas.width = width;
  if (videoCanvas.height !== height) videoCanvas.height = height;
  const ctx = videoCanvas.getContext('2d', {alpha: false});
  ctx.save();
  ctx.translate(width / 2, height / 2);
  ctx.rotate(turn * Math.PI / 180);
  ctx.translate(-picture.width / 2, -picture.height / 2);
  ctx.drawImage(picture, 0, 0);
  if (position) {
    const x = picture.width * position[0] / 65535;
    const y = picture.height * position[1] / 65535;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x + 12, y + 12);
    ctx.lineTo(x + 2, y + 16);
    ctx.closePath();
    ctx.fillStyle = 'white';
    ctx.fill();
    ctx.strokeStyle = '#172225';
    ctx.stroke();
  }
  ctx.restore();
}

function enterNativeVideo() {
  if (!videoStream || picture.hidden) return;
  try {
    paintNativeVideo();
    nativeVideo.muted = !videoAudio || muted;
    nativeVideo.webkitEnterFullscreen();
    videoFullscreen = true;
  } catch { nativeVideo.muted = true; }
}

function attachNativeAudio() {
  if (!audio || !videoStream || videoAudio) return;
  try {
    videoAudio = audio.createMediaStreamDestination();
    for (const track of videoAudio.stream.getAudioTracks()) videoStream.addTrack(track);
  } catch { videoAudio = undefined; }
}

function stopNativeVideo() {
  if (nativeVideo.webkitDisplayingFullscreen) nativeVideo.webkitExitFullscreen?.();
  videoStream?.getTracks().forEach(track => track.stop());
  nativeVideo.srcObject = null;
  nativeVideo.hidden = true;
  videoStream = undefined;
  videoCanvas = undefined;
  videoAudio = undefined;
  videoFullscreen = false;
}

nativeVideo.addEventListener('webkitendfullscreen', () => {
  videoFullscreen = false;
  nativeVideo.muted = true;
  setImmersive(false);
});

sound.hidden = document.body.dataset.audio !== 'yes' || !AudioPlayer;
sound.addEventListener('click', async () => {
  if (muted) {
    try {
      audio ||= new AudioPlayer();
      await audio.resume();
      attachNativeAudio();
      nextSound = 0;
    } catch {
      return;
    }
  } else {
    await audio.suspend();
  }
  muted = !muted;
  sound.setAttribute('aria-pressed', String(!muted));
  sound.textContent = muted ? 'Bật âm thanh' : 'Tắt âm thanh';
});

function showPointer() {
  pointer.toggleAttribute('hidden', picture.hidden || !position);
  if (position) {
    pointer.style.left = `${100 * position[0] / 65535}%`;
    pointer.style.top = `${100 * position[1] / 65535}%`;
  }
}

function clearPicture() {
  generation++;
  position = undefined;
  nextFrame = undefined;
  picture.hidden = true;
  showPointer();
}

async function showFrame() {
  if (decoding) return;
  decoding = true;
  while (nextFrame && !connection.signal.aborted) {
    const blob = new Blob([nextFrame], {type: 'image/jpeg'});
    const frameGeneration = generation;
    nextFrame = undefined;
    let frame;
    let url;
    try {
      if (window.createImageBitmap) {
        frame = await createImageBitmap(blob);
      } else {
        url = URL.createObjectURL(blob);
        frame = new Image();
        frame.src = url;
        await frame.decode();
      }
      if (frameGeneration !== generation || connection.signal.aborted) continue;
      const changed = picture.hidden || picture.width !== frame.width || picture.height !== frame.height;
      if (picture.width !== frame.width || picture.height !== frame.height) {
        picture.width = frame.width;
        picture.height = frame.height;
      }
      context.drawImage(frame, 0, 0);
      picture.hidden = false;
      status.hidden = true;
      showPointer();
      if (changed) { layout(); lockToImage(); }
      if (videoFullscreen) paintNativeVideo();
      else prepareNativeVideo();
    } catch { /* Keep the last complete image when a frame cannot be decoded. */ }
    finally {
      if (url) URL.revokeObjectURL(url);
      frame?.close?.();
    }
  }
  decoding = false;
}

function playSound(bytes) {
  if (muted || !audio || bytes.length < 8 || (bytes.length - 4) % 4 !== 0) return;
  const data = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const rate = data.getUint32(0, true);
  if (rate < 8000 || rate > 192000) return;
  const samples = (bytes.length - 4) / 4;
  const time = audio.currentTime;
  if (nextSound > time + 0.22) return;
  const buffer = audio.createBuffer(2, samples, rate);
  const left = buffer.getChannelData(0);
  const right = buffer.getChannelData(1);
  for (let i = 0; i < samples; i++) {
    left[i] = data.getInt16(4 + i * 4, true) / 32768;
    right[i] = data.getInt16(6 + i * 4, true) / 32768;
  }
  const player = audio.createBufferSource();
  player.buffer = buffer;
  player.connect(videoFullscreen && videoAudio ? videoAudio : audio.destination);
  if (nextSound < time) nextSound = time + 0.055;
  player.start(nextSound);
  nextSound += buffer.duration;
}

function receive(kind, payload) {
  if (kind === 1) {
    nextFrame = payload;
    void showFrame();
  } else if (kind === 2) {
    playSound(payload);
  } else if (kind === 3) {
    clearPicture();
    status.hidden = false;
    status.textContent = 'Đang chờ hình ảnh. Nếu cửa sổ đang thu nhỏ, hãy mở lại.';
  } else if (kind === 4) {
    const data = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    position = payload.length === 4 ? [data.getUint16(0), data.getUint16(2)] : undefined;
    showPointer();
    if (videoFullscreen) paintNativeVideo();
  }
}

function disconnected(reason = 'Mất kết nối với máy tính.') {
  if (videoFullscreen) void exitFullscreen();
  clearPicture();
  status.hidden = true;
  lost.start(reason);
}

async function view() {
  while (!connection.signal.aborted) {
    const current = new AbortController();
    attempt = current;
    const abort = () => current.abort();
    connection.signal.addEventListener('abort', abort, {once: true});
    let heartbeat;
    let reader;
    function expectData() {
      clearTimeout(heartbeat);
      heartbeat = setTimeout(abort, 7000);
    }
    try {
      expectData();
      const response = await fetch('stream', {cache: 'no-store', referrerPolicy: 'no-referrer', signal: current.signal});
      if (response.status === 410) {
        disconnected('Phiên chia sẻ đã kết thúc hoặc mã QR đã hết hạn.');
        return;
      }
      if (response.status === 429) {
        status.hidden = false;
        status.textContent = 'Đã đủ số thiết bị đang xem.';
        return;
      }
      if (!response.ok || !response.body || !response.headers.get('Content-Type')?.startsWith('application/octet-stream')) {
        throw new Error('stream unavailable');
      }
      reader = response.body.getReader();
      let remainder = new Uint8Array();
      while (!connection.signal.aborted) {
        const {value, done} = await reader.read();
        if (done) break;
        expectData();
        lost.recover();
        const bytes = new Uint8Array(remainder.length + value.length);
        bytes.set(remainder);
        bytes.set(value, remainder.length);
        const header = new DataView(bytes.buffer);
        let offset = 0;
        while (offset + 5 <= bytes.length) {
          const length = header.getUint32(offset + 1);
          if (length > 8 * 1024 * 1024) throw new Error('invalid frame');
          const end = offset + 5 + length;
          if (end > bytes.length) break;
          receive(bytes[offset], bytes.subarray(offset + 5, end));
          offset = end;
        }
        remainder = bytes.slice(offset);
      }
    } catch { /* Brief interruptions may recover before the countdown ends. */ }
    finally {
      clearTimeout(heartbeat);
      abort();
      reader?.releaseLock();
      connection.signal.removeEventListener('abort', abort);
      attempt = undefined;
    }
    if (connection.signal.aborted) break;
    disconnected();
    await new Promise(resolve => setTimeout(resolve, 1100));
  }
}

window.addEventListener('offline', () => {
  if (connection.signal.aborted) return;
  disconnected();
  attempt?.abort();
});
window.addEventListener('pagehide', () => {
  connection.abort();
  stopNativeVideo();
  audio?.close().catch(() => {});
});
window.addEventListener('pageshow', event => { if (event.persisted) location.reload(); });
void view();
