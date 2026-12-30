// node --test readers/read.test.mjs — needs the readers' packages (npm ci in this folder, or run it inside the image).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import AdmZip from 'adm-zip';

const READER = process.env.BENEDICT_READER ?? new URL('./read.mjs', import.meta.url).pathname;

function read(name, bytes, env = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'benedict-read-'));
  try {
    const input = join(dir, name);
    const output = join(dir, 'original.md');
    writeFileSync(input, bytes);
    const run = spawnSync('node', [READER, input, '1-5', output], { encoding: 'utf8', env: { ...process.env, ...env } });
    return { status: run.status, stderr: run.stderr, text: run.status === 0 ? readFileSync(output, 'utf8') : '' };
  } finally {
    rmSync(dir, { recursive: true });
  }
}

const RELS = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>';
const TYPES = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="bmp" ContentType="image/bmp"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>';

function docx(text) {
  const zip = new AdmZip();
  zip.addFile('[Content_Types].xml', Buffer.from(TYPES));
  zip.addFile('_rels/.rels', Buffer.from(RELS));
  zip.addFile('word/document.xml', Buffer.from(`<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>${text}</w:t></w:r></w:p></w:body></w:document>`));
  return zip;
}

function hwpx(text) {
  const zip = new AdmZip();
  zip.addFile('mimetype', Buffer.from('application/hwp+zip'));
  zip.addFile('META-INF/container.xml', Buffer.from('<?xml version="1.0" encoding="UTF-8"?><ocf:container xmlns:ocf="urn:oasis:names:tc:opendocument:xmlns:container"><ocf:rootfiles><ocf:rootfile full-path="Contents/content.hpf" media-type="application/hwpml-package+xml"/></ocf:rootfiles></ocf:container>'));
  zip.addFile('Contents/content.hpf', Buffer.from('<?xml version="1.0" encoding="UTF-8"?><opf:package xmlns:opf="http://www.idpf.org/2007/opf/"><opf:manifest><opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/></opf:manifest><opf:spine><opf:itemref idref="section0"/></opf:spine></opf:package>'));
  zip.addFile('Contents/section0.xml', Buffer.from(`<?xml version="1.0" encoding="UTF-8"?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p><hp:run><hp:t>${text}</hp:t></hp:run></hp:p></hs:sec>`));
  return zip;
}

// 300 MB of picture data that packs into a few hundred kilobytes, as an uncompressed scan does.
const PICTURE = Buffer.alloc(300 * 1048576);

test('the text of a document is read when its pictures unzip to more than the limit', () => {
  for (const [name, zip, picture] of [['original.hwpx', hwpx('검토 의견을 적는다'), 'BinData/image1.bmp'], ['original.docx', docx('검토 의견을 적는다'), 'word/media/image1.bmp']]) {
    const small = read(name, zip.toBuffer());
    assert.equal(small.status, 0, `${name} without the picture: ${small.stderr}`);
    zip.addFile(picture, PICTURE);
    const large = read(name, zip.toBuffer());
    assert.equal(large.status, 0, `${name}: ${large.stderr}`);
    assert.match(large.text, /검토 의견을 적는다/);
  }
});

test('a document whose text itself unzips to more than the limit is still refused', () => {
  const zip = docx('작은 글');
  zip.addFile('word/filler.xml', PICTURE);
  const out = read('original.docx', zip.toBuffer());
  assert.equal(out.status, 2, out.text.slice(0, 200));
  assert.match(out.stderr, /ZIP_BOMB/);
});

function eml(files) {
  const b64 = (t) => Buffer.from(t).toString('base64');
  const lines = [
    `Subject: =?UTF-8?B?${b64('투자 제안').slice(0, 8)}?=`, ` =?UTF-8?B?${b64('투자 제안').slice(8)}?=`,
    'From: =?UTF-8?Q?=EA=B9=80=EB=8C=80=ED=91=9C?= <ceo@example.com>', 'Date: Wed, 30 Dec 2026 09:00:00 +0900',
    'Content-Type: multipart/mixed; boundary="outer"', '', 'preamble', '--outer',
    'Content-Type: multipart/alternative; boundary=inner', '', '--inner',
    'Content-Type: text/plain; charset="ks_c_5601-1987"', 'Content-Transfer-Encoding: base64', '', 'vsiz58fPvLy/5A==', '--inner',
    'Content-Type: text/html; charset=utf-8', '', '<style>p{}</style><p>안녕하세요</p>', '--inner--',
  ];
  for (const [disposition, bytes] of files) {
    lines.push('--outer', 'Content-Type: application/octet-stream', `Content-Disposition: attachment; ${disposition}`, 'Content-Transfer-Encoding: base64', '', bytes.toString('base64').replace(/.{76}/g, '$&\r\n'));
  }
  return Buffer.from([...lines, '--outer--', ''].join('\r\n'));
}

test('a mail is read with its body first and then each file it carries', () => {
  const got = read('original.eml', eml([
    [`filename*=UTF-8''${encodeURIComponent('회사 소개.docx')}`, docx('매출은 십억 원이다').toBuffer()],
    [`filename="=?UTF-8?B?${Buffer.from('명단.txt').toString('base64')}?="`, Buffer.from('첫째 줄')],
    ['filename="movie.mp4"', Buffer.from('x')],
  ]));
  assert.equal(got.status, 0, got.stderr);
  assert.match(got.text, /^# 투자 제안\n/);
  assert.match(got.text, /From: 김대표 <ceo@example\.com>/);
  assert.match(got.text, /안녕하세요/);
  assert.doesNotMatch(got.text, /p\{\}|preamble/);
  assert.match(got.text, /Files in this mail \(3\)\n\n- 회사 소개\.docx\n- 명단\.txt\n- movie\.mp4/);
  assert.match(got.text, /File 1 in this mail: 회사 소개\.docx\n\n[\s\S]*매출은 십억 원이다/);
  assert.match(got.text, /File 2 in this mail: 명단\.txt\n\n첫째 줄/);
});

test('a mail that has only a web page is read as its text with its links', () => {
  const page = '<html><head><title>t</title></head><body><p>자료는 <a href="https://example.com/ir">여기</a> &amp; 아래</p></body></html>';
  const got = read('original.eml', Buffer.from(`Subject: 알림\nContent-Type: text/html; charset=utf-8\n\n${page}`));
  assert.equal(got.status, 0, got.stderr);
  assert.match(got.text, /^# 알림\n\n자료는 여기 \(https:\/\/example\.com\/ir\) & 아래/);
});

test('an archive is still read file by file', () => {
  const zip = new AdmZip();
  zip.addFile('a.txt', Buffer.from('가나다'));
  zip.addFile('b.docx', docx('라마바').toBuffer());
  const got = read('original.zip', zip.toBuffer());
  assert.equal(got.status, 0, got.stderr);
  assert.match(got.text, /Files in this archive \(2\)[\s\S]*File 1 in this archive: a\.txt\n\n가나다[\s\S]*File 2 in this archive: b\.docx\n\n[\s\S]*라마바/);
});

test('a personal paper inside an archive or a mail is kept by name only', () => {
  const zip = new AdmZip();
  zip.addFile('통장사본.txt'.normalize('NFD'), Buffer.from('비밀 내용')); // as macOS writes names
  zip.addFile('소개.txt', Buffer.from('읽는 내용'));
  const file = (name, text) => [`filename*=UTF-8''${encodeURIComponent(name)}`, Buffer.from(text)];
  const mail = eml([file('통장사본.txt', '비밀 내용'), file('소개.txt', '읽는 내용')]);
  for (const [name, bytes] of [['original.zip', zip.toBuffer()], ['original.eml', mail]]) {
    const got = read(name, bytes, { LIBRARY_SHELF_PRIVATE: '통장|신분증' });
    assert.equal(got.status, 0, got.stderr);
    assert.match(got.text.normalize('NFC'), /통장사본\.txt/);
    assert.match(got.text, /읽는 내용/);
    assert.doesNotMatch(got.text, /비밀 내용/, name);
  }
  // A closed original is not read inside one either, and no exception opens it.
  const got = read('original.zip', zip.toBuffer(), { LIBRARY_SHELF_CLOSED: '통장', LIBRARY_SHELF_PRIVATE_EXCEPT: '통장' });
  assert.equal(got.status, 0, got.stderr);
  assert.match(got.text, /읽는 내용/);
  assert.doesNotMatch(got.text, /비밀 내용/);
  // The pattern is written for the library's own program: (?i) is not known here, and nothing may break or be shown for it.
  for (const [setting, shown] of [['(?i)통장|ID CARD', true], ['(?i:통장)|(?P<x>신분증)', false]]) {
    const got = read('original.zip', zip.toBuffer(), { LIBRARY_SHELF_PRIVATE: setting });
    assert.equal(got.status, 0, got.stderr);
    assert.doesNotMatch(got.text, /비밀 내용/, setting);
    if (shown) assert.match(got.text, /읽는 내용/);
  }
});
