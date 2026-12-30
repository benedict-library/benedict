// Reads the requested pages of a shelf original for `benedict read --pages`.
// Usage: node read.mjs <original> <pages> <output.md>
// Text comes from kordoc, with OCR for pages that have no text layer (a PDF only when most of them have none). Slides (PPTX) also get the
// text in their pictures: kordoc leaves pictures out of slide text, so each picture on a requested
// slide is read with OCR and added under the slide's number. On failure the reason is written to
// standard error as one JSON line and the exit status is 2.
// An archive (ZIP) is read file by file: page N is the N-th readable file in it (documents and
// pictures, each from its first pages), and page 1 also lists every file the archive holds.
// A mail (EML) is read the same way: page 1 is the mail itself with the list of its files, and page N + 1 is the N-th
// readable file in it.
import { readFileSync, statSync, writeFileSync } from 'node:fs';
import { parse } from 'kordoc';
import AdmZip from 'adm-zip';
import sharp from 'sharp';
import { readMail } from './mail.mjs';

const MIN_BYTES = Number(process.env.BENEDICT_PICTURE_MIN_BYTES ?? 30000);
const MAX_PICTURES = Number(process.env.BENEDICT_PICTURE_MAX ?? 24);
const PICTURE = /\.(png|jpe?g|gif|bmp|webp|tiff?)$/i;
// A picture is shrunk before OCR: a full-size photo decodes to hundreds of megabytes, more than a small
// library container has, and text stays readable at this size.
const MAX_SIDE = Number(process.env.BENEDICT_PICTURE_MAX_SIDE ?? 2000);
sharp.cache(false);
sharp.concurrency(1);

async function shrink(bytes) {
  return sharp(bytes, { limitInputPixels: 268402689 })
    .rotate()
    .resize({ width: MAX_SIDE, height: MAX_SIDE, fit: 'inside', withoutEnlargement: true })
    .png()
    .toBuffer();
}

function fail(code, error) {
  process.stderr.write(JSON.stringify({ code, error: String(error).slice(0, 300) }) + '\n');
  process.exit(2);
}

function pageList(spec) {
  const out = [];
  for (const part of spec.split(',')) {
    const [a, b = a] = part.split('-').map(Number);
    for (let n = a; n <= b; n++) out.push(n);
  }
  return out;
}

// A PDF is read from its text layer first. Reading its pages as pictures takes about ten times as long (a report's
// first 20 pages: 4 s from the text layer, 36 s with OCR), so OCR runs only when most requested pages have no text.
function needsOcr(result, pages) {
  const warnings = (result.warnings || []).filter((w) => w.code === 'NEEDS_OCR');
  // A PDF without text on any page gets one warning for the whole document.
  if (warnings.some((w) => w.page == null)) return true;
  const count = result.metadata?.pageCount ?? Infinity;
  const asked = pageList(pages).filter((n) => n <= count);
  const empty = new Set(
    warnings.filter((w) => asked.includes(w.page)).map((w) => w.page),
  );
  return empty.size * 2 > Math.max(asked.length, 1);
}

// An office document (HWPX, DOCX, XLSX, PPTX) is an archive, and kordoc refuses one that unzips to more than its limit. Of
// 43 documents refused on one shelf the pictures were the size, not the text. Such a document is read once more from its
// text parts alone, packed again without the pictures; the limit holds for those parts as well.
const TEXT_PART = /(^mimetype|\.(xml|rels|hpf|vml))$/i;
const TEXT_MAX = 256 * 1048576;

function textParts(bytes) {
  const kept = new AdmZip(bytes).getEntries().filter((e) => !e.isDirectory && TEXT_PART.test(e.entryName));
  if (!kept.length || kept.reduce((sum, e) => sum + e.header.size, 0) > TEXT_MAX) return null;
  const out = new AdmZip();
  for (const e of kept) out.addFile(e.entryName, e.getData());
  return out.toBuffer();
}

async function parseDocument(bytes, options) {
  const first = await parse(bytes, options);
  if (first.success || first.code !== 'ZIP_BOMB') return first;
  const parts = textParts(bytes);
  return parts ? parse(parts, options) : first;
}

async function parsePdf(bytes, pages) {
  const first = await parse(bytes, { ocr: false, pages });
  if (!first.success || !needsOcr(first, pages)) return first;
  return parse(bytes, { ocr: true, pages });
}

async function slidePictures(bytes, pages) {
  const zip = new AdmZip(bytes);
  const seen = new Set();
  const parts = [];
  let read = 0;
  for (const n of pageList(pages)) {
    const rels = zip.getEntry(`ppt/slides/_rels/slide${n}.xml.rels`);
    if (!rels) continue;
    const texts = [];
    for (const [, target] of rels.getData().toString('utf8').matchAll(/Target="\.\.\/media\/([^"]+)"/g)) {
      if (!PICTURE.test(target) || seen.has(target) || read >= MAX_PICTURES) continue;
      seen.add(target);
      const entry = zip.getEntry(`ppt/media/${target}`);
      if (!entry || entry.header.size < MIN_BYTES) continue;
      read++;
      let picture;
      try {
        picture = await shrink(entry.getData());
      } catch {
        continue;
      }
      const r = await parse(picture, { ocr: true });
      if (!r.success) {
        if (r.code === 'MISSING_DEPENDENCY') fail(r.code, r.error);
        continue;
      }
      const text = (r.markdown || '').trim();
      if (text) texts.push(text);
    }
    if (texts.length) parts.push(`## Pictures on slide ${n} (OCR)\n\n${texts.join('\n\n')}`);
  }
  return parts.length ? '\n\n' + parts.join('\n\n') + '\n' : '';
}

const INNER = /\.(pdf|hwp|hwpx|docx|xlsx|pptx|txt|md|csv|png|jpe?g)$/i;
const INNER_MAX = Number(process.env.BENEDICT_ARCHIVE_MAX_MB ?? 200) * 1048576;
// The first pages of each file: more pages at once take more memory than a small library container has.
const INNER_PAGES = process.env.BENEDICT_ARCHIVE_PAGES ?? '1-5';
const ARCHIVE_MAX = Number(process.env.BENEDICT_ARCHIVE_FILE_MAX_MB ?? 500) * 1048576;

// Archives made on Korean Windows store names in CP949 without the UTF-8 flag.
function entryName(e) {
  if (e.header.flags & 0x800) return e.entryName;
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(e.rawEntryName);
  } catch {
    return new TextDecoder('euc-kr').decode(e.rawEntryName);
  }
}

// Personal papers are kept by name only, also when an archive or a mail carries them.
// The library's own program reads the pattern too, and knows more forms: its leading (?i) is a flag here. With one that
// means nothing here every file inside is kept by name only, and nothing is excepted.
function pattern(setting, unknown) {
  const text = process.env[setting];
  if (!text?.trim()) return null;
  const [, flags = '', rest] = /^(?:\(\?([imsu]+)\))?([\s\S]*)$/.exec(text);
  try {
    return new RegExp(rest, [...new Set(flags.replace('u', ''))].join(''));
  } catch {
    return unknown;
  }
}
const PRIVATE = pattern('LIBRARY_SHELF_PRIVATE', { test: () => true });
const PRIVATE_EXCEPT = pattern('LIBRARY_SHELF_PRIVATE_EXCEPT', null);
const CLOSED = pattern('LIBRARY_SHELF_CLOSED', { test: () => true });

/** The text of one file held in an archive or a mail, or the reason it was not read. */
async function inner(name, size, data) {
  const known = name.normalize('NFC');
  if (CLOSED?.test(known) || (PRIVATE?.test(known) && !PRIVATE_EXCEPT?.test(known.split('/').pop()))) return '(not read: kept by name only)';
  const ext = name.split('.').pop().toLowerCase();
  if (size > INNER_MAX) return `(not read: ${Math.round(size / 1048576)} MB is over the ${INNER_MAX / 1048576} MB limit)`;
  if (['txt', 'md', 'csv'].includes(ext)) return data().toString('utf8');
  const picture = PICTURE.test(name);
  let r = { success: true, markdown: '' };
  if (picture) {
    if (size >= MIN_BYTES) {
      try {
        r = await parse(await shrink(data()), { ocr: true });
      } catch {
        r = { success: false, code: 'PICTURE' };
      }
    }
  } else {
    r = ext === 'pdf'
      ? await parsePdf(data(), INNER_PAGES)
      : await parseDocument(data(), { ocr: true, pages: INNER_PAGES, ...(ext === 'pptx' ? { images: false } : {}) });
  }
  if (!r.success && r.code === 'MISSING_DEPENDENCY') fail(r.code, r.error);
  if (!r.success) return `(not read: ${r.code || 'FAILED'})`;
  return (r.markdown || '').trim() || (picture ? '(no text in this picture)' : '');
}

async function archive(path, pages) {
  // The whole archive is held in memory while it is read.
  if (statSync(path).size > ARCHIVE_MAX) fail('ARCHIVE_TOO_LARGE', `over ${ARCHIVE_MAX / 1048576} MB`);
  const zip = new AdmZip(path);
  const entries = zip.getEntries().filter((e) => !e.isDirectory && !/(^|\/)(__MACOSX|\.)/.test(e.entryName));
  const names = entries.map(entryName);
  const readable = names.map((n, i) => i).filter((i) => INNER.test(names[i]));
  const wanted = pageList(pages);
  const parts = [];
  if (wanted.includes(1)) {
    parts.push(`## Files in this archive (${entries.length})\n\n` + names.slice(0, 300).map((n) => `- ${n}`).join('\n'));
  }
  for (const n of wanted) {
    const i = readable[n - 1];
    if (i === undefined) continue;
    const text = await inner(names[i], entries[i].header.size, () => entries[i].getData());
    parts.push(`## File ${n} in this archive: ${names[i]}\n\n${text}`);
  }
  return parts.join('\n\n') + '\n';
}

async function mail(path, pages) {
  if (statSync(path).size > ARCHIVE_MAX) fail('ARCHIVE_TOO_LARGE', `over ${ARCHIVE_MAX / 1048576} MB`);
  const m = readMail(readFileSync(path));
  const readable = m.files.filter((f) => INNER.test(f.name));
  const parts = [];
  for (const n of pageList(pages)) {
    if (n === 1) {
      const head = [['From', m.from], ['To', m.to], ['Cc', m.cc], ['Date', m.date]].filter(([, v]) => v).map(([k, v]) => `- ${k}: ${v}`);
      const files = m.files.map((f) => `- ${f.name}`).join('\n');
      parts.push([`# ${m.subject || '(no subject)'}`, head.join('\n'), m.text, files && `## Files in this mail (${m.files.length})\n\n${files}`].filter(Boolean).join('\n\n'));
      continue;
    }
    const f = readable[n - 2];
    if (f) parts.push(`## File ${n - 1} in this mail: ${f.name}\n\n${await inner(f.name, f.bytes.length, () => f.bytes)}`);
  }
  return parts.join('\n\n') + '\n';
}

const [input, pages, output] = process.argv.slice(2);
if (!input || !pages || !output) fail('USAGE', 'node read.mjs <original> <pages> <output.md>');
const holder = { zip: archive, eml: mail }[input.toLowerCase().split('.').pop()];
if (holder) {
  try {
    writeFileSync(output, await holder(input, pages));
  } catch (e) {
    fail('THROW', e);
  }
  process.exit(0);
}
const bytes = readFileSync(input);
const slides = input.toLowerCase().endsWith('.pptx');
let result;
try {
  // Slide pictures are read below; leaving them out of kordoc keeps large decks under its unzip limit.
  result = input.toLowerCase().endsWith('.pdf')
    ? await parsePdf(bytes, pages)
    : await parseDocument(bytes, { ocr: true, pages, ...(slides ? { images: false } : {}) });
} catch (e) {
  fail('THROW', e);
}
if (!result.success) fail(result.code || 'FAILED', result.error || '');
let markdown = result.markdown || '';
if (slides) markdown += await slidePictures(bytes, pages);
writeFileSync(output, markdown);
