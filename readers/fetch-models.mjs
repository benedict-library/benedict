// Puts kordoc's OCR models into a directory when the image is built, so OCR runs without a network
// (KORDOC_MODEL_CACHE, KORDOC_OFFLINE=1). The files and hashes are the ones kordoc 4.25.11 asks for
// (src/ocr/models.ts: PP-OCRv5 mobile detection, Korean recognition and its dictionary).
import { createHash } from 'node:crypto';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const MODELS = [
  { file: 'det.onnx', url: 'https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/main/inference.onnx', sha256: 'a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d' },
  { file: 'rec_korean.onnx', url: 'https://huggingface.co/PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx', sha256: '92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08' },
  { file: 'rec_korean.yml', url: 'https://huggingface.co/PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml', sha256: 'f757fa1c40e99edcf27e9cce879b93eb2a51fa46f5ef39095689b8c37dd75998' },
];

const dir = join(process.argv[2] ?? 'models', 'ppocr');
mkdirSync(dir, { recursive: true });
for (const m of MODELS) {
  const res = await fetch(m.url);
  if (!res.ok) throw new Error(`${m.url}: HTTP ${res.status}`);
  const bytes = Buffer.from(await res.arrayBuffer());
  const got = createHash('sha256').update(bytes).digest('hex');
  if (got !== m.sha256) throw new Error(`${m.file}: SHA-256 ${got}, expected ${m.sha256}`);
  writeFileSync(join(dir, m.file), bytes);
}
