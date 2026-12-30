// Splits a mail kept as it arrived (.eml, RFC 5322 and MIME) into its headers, its body text and its files.
// The bytes are handled as a latin1 string, one character per byte, until the character set of a part is known.

function decode(bytes, charset) {
  const label = { ks_c_5601_1987: 'euc-kr', 'ks_c_5601-1987': 'euc-kr', cp949: 'euc-kr' }[charset?.toLowerCase()] ?? charset;
  try {
    return new TextDecoder(label || 'utf-8').decode(bytes);
  } catch {
    return new TextDecoder('utf-8').decode(bytes);
  }
}

function quotedPrintable(text) {
  return Buffer.from(text.replace(/=[ \t]*\r?\n/g, '').replace(/=([0-9a-f]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16))), 'latin1');
}

// "=?UTF-8?B?...?=" in a header. Words in a row are one text: a character can be split between two of them.
function words(value) {
  const joined = value.replace(/(\?=)\s+(?==\?)/g, '$1');
  const text = joined.replace(/(?:=\?[^?\s]+\?[bq]\?[^?]*\?=)+/gi, (run) => {
    const parts = [...run.matchAll(/=\?([^?*\s]+)[^?\s]*\?([bq])\?([^?]*)\?=/gi)];
    const bytes = parts.map(([, , kind, body]) =>
      kind.toLowerCase() === 'b' ? Buffer.from(body, 'base64') : quotedPrintable(body.replace(/_/g, ' ')));
    return parts.every((p) => p[1].toLowerCase() === parts[0][1].toLowerCase())
      ? decode(Buffer.concat(bytes), parts[0][1])
      : parts.map((p, i) => decode(bytes[i], p[1])).join('');
  });
  // A header written without encoding is UTF-8 in practice.
  return /[\x80-\xff]/.test(text) && !/[^\x00-\xff]/.test(text) ? decode(Buffer.from(text, 'latin1')) : text;
}

function split(raw) {
  const end = raw.search(/\r?\n\r?\n/);
  const head = end < 0 ? raw : raw.slice(0, end);
  const headers = {};
  for (const line of head.replace(/\r?\n[ \t]+/g, ' ').split(/\r?\n/)) {
    const at = line.indexOf(':');
    if (at > 0) headers[line.slice(0, at).trim().toLowerCase()] ??= line.slice(at + 1).trim();
  }
  return { headers, body: end < 0 ? '' : raw.slice(end).replace(/^\r?\n\r?\n/, '') };
}

// A parameter of Content-Type or Content-Disposition, also in the RFC 2231 form (name*=UTF-8''..., name*0=...).
function parameter(value, name) {
  const found = {};
  for (const [, key, quoted, plain] of (value ?? '').matchAll(/;\s*([^\s=;]+)\s*=\s*(?:"((?:[^"\\]|\\.)*)"|([^;]*))/g)) {
    found[key.toLowerCase()] = quoted !== undefined ? quoted.replace(/\\(.)/g, '$1') : plain.trim();
  }
  if (found[name] !== undefined) return words(found[name]);
  const pieces = Object.keys(found).filter((k) => k.startsWith(`${name}*`))
    .sort((a, b) => parseInt(a.slice(name.length + 1) || 0, 10) - parseInt(b.slice(name.length + 1) || 0, 10));
  if (!pieces.length) return '';
  const whole = pieces.map((k) => found[k]).join('');
  const [, charset, coded] = whole.match(/^([^']*)'[^']*'([\s\S]*)$/) ?? [null, 'utf-8', whole];
  return decode(Buffer.from(coded.replace(/%([0-9a-f]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16))), 'latin1'), charset);
}

const ENTITY = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' };

function plain(html) {
  return html
    .replace(/<(style|script|head)\b[\s\S]*?<\/\1>/gi, '')
    .replace(/<a\b[^>]*?href\s*=\s*["']?(https?:[^"'\s>]+)[^>]*>([\s\S]*?)<\/a>/gi, (_, url, label) => `${label} (${url})`)
    .replace(/<(br|\/p|\/div|\/tr|\/li|\/h\d)\b[^>]*>/gi, '\n')
    .replace(/<[^>]+>/g, ' ')
    .replace(/&(?:#(\d+)|#x([0-9a-f]+)|(\w+));/gi, (all, dec, hex, name) =>
      dec || hex ? String.fromCodePoint(Math.min(parseInt(dec ?? hex, dec ? 10 : 16), 0x10ffff)) : ENTITY[name.toLowerCase()] ?? all)
    .split('\n').map((l) => l.replace(/[ \t\r\u00a0]+/g, ' ').trim()).join('\n').replace(/\n{3,}/g, '\n\n').trim();
}

function walk(raw, out) {
  const { headers, body } = split(raw);
  const type = headers['content-type'] ?? 'text/plain';
  const kind = type.split(';')[0].trim().toLowerCase();
  const boundary = kind.startsWith('multipart/') && parameter(type, 'boundary');
  if (boundary) {
    const parts = `\n${body}`.split(`\n--${boundary}`).slice(1);
    for (const part of parts) {
      if (part.startsWith('--')) break;
      walk(part.replace(/^[^\n]*\n/, '').replace(/\r$/, ''), out);
    }
    return headers;
  }
  const encoding = (headers['content-transfer-encoding'] ?? '').toLowerCase();
  const bytes = encoding === 'base64' ? Buffer.from(body, 'base64')
    : encoding === 'quoted-printable' ? quotedPrintable(body) : Buffer.from(body, 'latin1');
  const disposition = headers['content-disposition'];
  const name = (parameter(disposition, 'filename') || parameter(type, 'name')).normalize('NFC');
  if (name || /^attachment/i.test(disposition ?? '') || kind === 'message/rfc822') {
    out.files.push({ name: name || (kind === 'message/rfc822' ? 'message.eml' : 'attachment'), bytes });
  } else if (kind === 'text/html') {
    out.html.push(plain(decode(bytes, parameter(type, 'charset'))));
  } else if (kind.startsWith('text/')) {
    out.text.push(decode(bytes, parameter(type, 'charset')).replace(/\r\n/g, '\n').trim());
  }
  return headers;
}

/** { subject, from, to, cc, date, text, files: [{ name, bytes }] } */
export function readMail(bytes) {
  const out = { text: [], html: [], files: [] };
  const headers = walk(bytes.toString('latin1'), out);
  const header = (name) => words(headers[name] ?? '');
  const text = out.text.filter(Boolean).join('\n\n') || out.html.filter(Boolean).join('\n\n');
  return { subject: header('subject'), from: header('from'), to: header('to'), cc: header('cc'), date: header('date'), text, files: out.files };
}
