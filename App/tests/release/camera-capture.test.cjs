const fs = require('node:fs');
const assert = require('node:assert/strict');
const ts = require('typescript');
const { test } = require('node:test');
const path = require('node:path');
const root = path.resolve(__dirname, '../..');
const source = fs.readFileSync(path.join(root, 'src/utils/cameraCapture.ts'), 'utf8');
const moduleMock = { exports: {} };
new Function('module', 'exports', ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText)(moduleMock, moduleMock.exports);
const { usesNativeCameraPicker, stopCameraStream, cameraFileName, normalizeCameraFile, cameraErrorMessage, captureVideoFrame } = moduleMock.exports;

test('Android uses native picker; desktop uses live preview', () => {
  assert.equal(usesNativeCameraPicker('Mozilla/5.0 (Linux; Android 14; Tablet) AppleWebKit'), true);
  assert.equal(usesNativeCameraPicker('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'), false);
});
test('tablet original bytes and type are retained', async () => {
  const file = new File([new Uint8Array([255,216,255,217])], 'test.jpg', {type:'image/jpeg'});
  assert.equal(normalizeCameraFile(file), file);
  assert.deepEqual(new Uint8Array(await file.arrayBuffer()), new Uint8Array([255,216,255,217]));
});
test('missing MIME type normalized without recompression', async () => {
  const file = new File(['abc'], 'CAM.JPG', { lastModified: 42 });
  const result = normalizeCameraFile(file);
  assert.equal(result.type, 'image/jpeg');
  assert.equal(result.lastModified, 42);
  assert.equal(await result.text(), 'abc');
});
test('empty and unsupported files rejected', () => {
  assert.throws(() => normalizeCameraFile(new File([], 'empty.jpg', {type:'image/jpeg'})), /leer/);
  assert.throws(() => normalizeCameraFile(new File(['x'], 'file.pdf', {type:'application/pdf'})), /Bilddatei/);
});
test('camera tracks are all stopped', () => {
  let calls = 0;
  stopCameraStream({getTracks: () => [{stop: () => calls++},{stop: () => calls++}]});
  assert.equal(calls, 2);
  stopCameraStream(null);
});
test('permission errors are explained and a filename is generated', () => {
  assert.match(cameraErrorMessage({name:'NotAllowedError'}), /Kameraberechtigung/);
  assert.match(cameraErrorMessage({name:'NotFoundError'}), /Keine Kamera/);
  assert.equal(cameraFileName(new Date('2026-12-12T12:00:00Z')), 'Foto-2026-12-12T12-00-00-000Z.jpg');
});
test('desktop frame uses actual video resolution and returns JPEG File', async () => {
  const video = { videoWidth: 1920, videoHeight: 1080, readyState: 2 };
  let drawArgs;
  const canvas = { width: 0, height: 0, getContext: () => ({drawImage: (...args) => {drawArgs = args;}}), toBlob: (cb, type) => cb(new Blob(['photo'], {type})) };
  const file = await captureVideoFrame(video, canvas);
  assert.deepEqual(drawArgs, [video, 0, 0, 1920, 1080]);
  assert.equal(canvas.width, 1920);
  assert.equal(canvas.height, 1080);
  assert.equal(file.type, 'image/jpeg');
  assert.equal(await file.text(), 'photo');
});
test('unready frames and null encoding rejected', async () => {
  await assert.rejects(captureVideoFrame({videoWidth:0,videoHeight:0,readyState:0}, {}), /noch nicht bereit/);
  await assert.rejects(captureVideoFrame({videoWidth:1,videoHeight:1,readyState:2}, {getContext:()=>({drawImage(){}}),toBlob: cb => cb(null)}), /nicht erstellt/);
});
