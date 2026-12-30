//! Mask personal data in command results before they reach an agent or a
//! language model. Korean identifiers: resident and foreign registration numbers
//! keep the birth date and one digit (900101-1******), mobile numbers keep the
//! first and last groups (010-****-5678), sole-proprietor business numbers keep
//! three leading and two trailing digits; card, account, passport and driver
//! licence numbers and personal e-mail become labels; a person's name keeps the
//! first and last syllable (홍*동). A birth date after its label, a home address
//! and the unit of a building (106동 605호) become labels. Public organisation data
//! stays: corporate business numbers, landlines, role mailboxes such as info@ and
//! the street address of a company.

use regex::Regex;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

const ACCOUNT_WORDS: [&str; 5] = ["계좌", "은행", "입금", "예금", "통장"];
const PASSPORT_WORDS: [&str; 1] = ["여권"];
const ROLE_MAIL: [&str; 14] = [
    "info",
    "contact",
    "admin",
    "help",
    "support",
    "sales",
    "press",
    "ir",
    "hr",
    "office",
    "master",
    "webmaster",
    "noreply",
    "no-reply",
];
const SURNAMES: &str = "김이박최정강조윤장임한오서신권황안송류유전홍고문양손배백허남심노하곽성차주우구민진나지엄원천방공현함변염여추도소석선설마길연위표명기반왕금옥육인맹제모탁국어은편용예경봉사부";
const COMPOUND: [&str; 7] = ["남궁", "황보", "제갈", "선우", "독고", "사공", "서문"];
const TITLES: [&str; 26] = [
    "대표",
    "이사",
    "팀장",
    "매니저",
    "과장",
    "부장",
    "차장",
    "대리",
    "사원",
    "실장",
    "본부장",
    "상무",
    "전무",
    "사장",
    "회장",
    "교수",
    "박사",
    "심사역",
    "변호사",
    "회계사",
    "책임",
    "선임",
    "님",
    "씨",
    "PM",
    "CEO",
];
const NAME_LABELS: [&str; 4] = ["성명", "이름", "담당자", "작성자"];
const ORG_ENDS: [&str; 16] = [
    "전자",
    "전력",
    "은행",
    "증권",
    "산업",
    "그룹",
    "기술",
    "바이오",
    "회사",
    "상사",
    "물산",
    "투자",
    "벤처스",
    "파트너스",
    "랩",
    "재단",
];

/// Common words that start with a surname syllable (정리, 구매, 이동). Before a title they are not names:
/// 정리해 대표님, 구매는 대표님. A word that could also be a two-syllable name (이유, 하나) is left out.
const WORDS: &str = "\
    강의 강사 강점 강제 경계 경고 경로 경우 경험 고객 고객사 고유 고장 고정 고침 공개 공격 공고 공부 공식 \
    공용 공유 공통 공간 과제 구간 구독 구매 구분 구성 구조 구축 구현 국가 국내 권고 권장 권한 규모 규칙 금액 \
    금지 기간 기계 기관 기기 기능 기대 기록 기반 기본 기술 기업 기억 기존 기준 기획 길이 나머지 나중 내부 \
    노트북 노출 도구 도달 도메인 도서관 도입 동작 마감 마을 마지막 마케팅 맥락 명단 명령 명세 모델 모니터 모든 \
    모습 모음 목록 목적 목차 목표 문단 문서 문안 문의 문자 문장 문제 문항 문구 반대 반복 반영 반응 방문 방법 \
    방식 방향 배분 배정 배치 배포 배경 변경 변화 변수 봉투 부분 부족 부탁 부하 분류 사본 사서 사서팀 사업 \
    사용 사이 사진 사항 사후 서가 서류 서류철 서명 서버 서비스 선택 선례 선행 설계 설계자 설명 설정 설치 성공 \
    성과 성능 소개 소급 소재 손질 수정 승인 신규 신설 신청 신호 신호등 안건 안내 안전 양식 양쪽 어드민 어댑터 \
    여부 여기 연결 연구 연락 예시 예산 예약 예외 예제 예측 오늘 오류 오전 오후 오판 오탐 요청 용도 용어 우리 \
    우선 우선순위 운영 원문 원본 원인 원칙 위계 위반 위치 위키 위험 육성 은행 이관 이동 이름 이메일 이번 이슈 \
    이전 이탈 이후 이력 인계 인사 인쇄 인용 인자 인증 인터뷰 인프라 인코딩 임계 임시 임직원 장면 장비 장부 \
    장치 전달 전략 전부 전송 전용 전제 전체 전환 전화 정답 정답지 정리 정보 정본 정비 정책 정정 정족수 정의 \
    정확성 제목 제안 제출 제품 제한 조건 조사 조직 조절 조정 조치 조합 조항 조회 주간 주민번호 주소 주장 주제 \
    주체 지금 지난 지시 지시문 지식 지역 지우기 지원 지적 지점 지정 지침 지표 진단 진행 차례 차이 최근 최신 \
    최종 추가 추정 추진 추천 추출 표본 표시 표준 표현 하위 한계 함께 함수 현장 현재 현황 화면 확인 회사 회의 \
    회의록 회의실 회신 모두 하지만 고치기 고르기 이용률 선형회귀 사서실 손해배상 사용자 사용료 사용량 문제점 모양 \
    사건 부재 모순 도달점 국세청 이용자 연속성 한국어 인간 사람 인원 인물 유료 공식몰 고침안 구체안 \
    사업주 사업장 변리사 백엔드 한글 추적 하단 정돈 임베딩 이미지 이야기 편집기 편의 추세 표기 연동 우위 오퍼스 \
    도량형 배지 방안 사고 사례 사유 심사 신청자 안전성 어휘 연락처 제거 제어 제외 지분 지연 진술 최고점 위상 \
    위임 원글 원안 원천 이식 인구 정렬 조작 조립 주석 문턱 마찰 구상 기사 기한 기획자 기록자 노이즈 모듈 부담 \
    부서 부품 소비자 소기업 오독 육성사업 전적 최대주주 최초 추후 현행 이틀 여러";
/// The same, for words that are written only this way.
const WHOLE: &str = "\
    이제 어제 반드시 이번엔 이후엔 하고 하는 하면 하며 하려는 하려면 하려다 하기로 하거나 이고 이라 이라고 \
    이라는 이라며 이며 이면 이므로 이나 이는 이를 이것은 이어서 이어지고 이어지는 이었고 이었으나 위해 위한 위에 \
    위에서 전에 전에는 전엔 정말 정확히 정확한 정하고 정하거나 정했으며 정할까 남기고 남길지 남길지는 남겨 나서 \
    나오면 나온다 나오므로 나왔으나 나가면 나가던 나가려면 나누고 안에서 안에 안을 안의 안이며 안이라 어려워 \
    어렵다는 어디부터 어떠한 여쭈어 주어지자 주려면 지우고 지우려면 지울지 지키고 지키며 지켜 고치는 고치고 고칠지 \
    고칠지는 고쳤다고 고쳤지만 고쳐 고르는 고르거나 모르는 모르면 모아서 부터 부터는 부르고 하나의 하나에 하나만 \
    하나로 하루에만 한눈에 한다는 한쪽만 길이는 길은 길을 길면 기다려 기대는 기존부터 남았는지 오면 사라져 표에 \
    표에서";
/// Particles and endings that follow a word. The ones a given name can end in (은, 이, 라) are judged apart.
const ENDINGS: &str = "\
    는 를 을 에 의 와 과 로 가 으로 에서 에는 에도 에게 부터 까지 마다 처럼 보다 하고 하는 하면 하여 하며 \
    하자 하다 해 해서 했 했고 되고 되는 되면 되어 되다 된 하거나 이라 이라서 이라고 이고 이면 이나 이며 \
    이었고 들 들을 들은 들이 할지 엔";

struct Hit {
    start: usize,
    end: usize,
    text: String,
    kind: &'static str,
}

fn is_hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

fn before(chars: &[char], i: usize, n: usize) -> String {
    chars[i.saturating_sub(n)..i].iter().collect()
}

fn has_any(hay: &str, words: &[&str]) -> bool {
    words.iter().any(|w| hay.contains(w))
}

/// The letter of an escape such as \\n written out in text (code, logs, JSON inside a
/// string) is a boundary, not part of the number or address after it.
fn escape_letter(chars: &[char], i: usize) -> bool {
    i > 0 && chars[i - 1] == '\\' && "ntr".contains(chars[i])
}

/// Stars before a number belong to it only when they continue digits (010****5678);
/// markdown bold before a number (**010-…) does not.
fn stars_continue_digits(chars: &[char], i: usize) -> bool {
    let mut k = i;
    while k > 0 && chars[k - 1] == '*' {
        k -= 1;
    }
    k > 0 && chars[k - 1].is_ascii_digit()
}

fn emails(chars: &[char], hits: &mut Vec<Hit>) {
    let local_ok = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let dom_ok = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
    for (at, &c) in chars.iter().enumerate() {
        if c != '@' {
            continue;
        }
        let mut s = at;
        while s > 0 && local_ok(chars[s - 1]) && !escape_letter(chars, s - 1) {
            s -= 1;
        }
        let mut e = at + 1;
        while e < chars.len() && dom_ok(chars[e]) {
            e += 1;
        }
        while e > at + 1 && chars[e - 1] == '.' {
            e -= 1;
        }
        let local: String = chars[s..at].iter().collect();
        let domain: String = chars[at + 1..e].iter().collect();
        let tld_ok = domain
            .rsplit('.')
            .next()
            .is_some_and(|t| t.len() >= 2 && t.chars().all(|c| c.is_ascii_alphabetic()));
        if local.is_empty() || !domain.contains('.') || !tld_ok {
            continue;
        }
        if ROLE_MAIL.contains(&local.to_ascii_lowercase().as_str()) {
            continue;
        }
        hits.push(Hit {
            start: s,
            end: e,
            text: "[이메일]".into(),
            kind: "email",
        });
    }
}

fn numbers(chars: &[char], hits: &mut Vec<Hit>) {
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        let plus = c == '+' && i + 1 < n && chars[i + 1].is_ascii_digit();
        if !(c.is_ascii_digit() || plus) {
            i += 1;
            continue;
        }
        let prev_bad = i > 0 && {
            let p = chars[i - 1];
            (p.is_ascii_alphanumeric() && !escape_letter(chars, i - 1))
                || (p == '*' && stars_continue_digits(chars, i))
                || ((p == '.' || p == ',' || p == ':') && i > 1 && chars[i - 2].is_ascii_digit())
        };
        let start = i;
        let mut j = if plus { i + 1 } else { i };
        let mut groups: Vec<String> = Vec::new();
        let mut ends: Vec<usize> = Vec::new();
        let mut spaced: Vec<bool> = Vec::new();
        loop {
            let gs = j;
            while j < n && (chars[j].is_ascii_digit() || (chars[j] == '*' && j > gs)) {
                j += 1;
            }
            groups.push(chars[gs..j].iter().collect());
            ends.push(j);
            let sep = if j + 2 < n && chars[j] == ' ' && chars[j + 1] == '-' && chars[j + 2] == ' '
            {
                3
            } else if j < n && (chars[j] == '-' || chars[j] == ' ') {
                1
            } else {
                0
            };
            if sep > 0 && j + sep < n && chars[j + sep].is_ascii_digit() {
                spaced.push(sep == 1 && chars[j] == ' ');
                j += sep;
            } else {
                break;
            }
        }
        let mut end = j;
        // Markdown bold right after a number (**010-1234-5678**) is not part of it: stars are
        // dropped only when the number matches without them, so a masked number keeps its stars.
        let trail = groups
            .last()
            .map_or(0, |g| g.chars().rev().take_while(|&c| c == '*').count());
        if trail > 0 && groups.last().is_some_and(|g| g.chars().count() > trail) {
            let mut bare = groups.clone();
            let last = bare.pop().unwrap_or_default();
            bare.push(last.chars().take(last.chars().count() - trail).collect());
            let lens: Vec<usize> = groups.iter().map(|g| g.chars().count()).collect();
            let bare_lens: Vec<usize> = bare.iter().map(|g| g.chars().count()).collect();
            let ctx = before(chars, start, 20);
            if classify(plus, &lens, &groups.concat(), lens.iter().sum(), &ctx).is_none()
                && classify(
                    plus,
                    &bare_lens,
                    &bare.concat(),
                    bare_lens.iter().sum(),
                    &ctx,
                )
                .is_some()
            {
                groups = bare;
                end = j - trail;
            }
        }
        // A number followed by a space and another number (010-1234-5678 9시) is the number
        // alone: trailing space-separated groups are dropped only when the rest then matches.
        {
            let ctx = before(chars, start, 20);
            let matches = |g: &[String]| {
                let lens: Vec<usize> = g.iter().map(|x| x.chars().count()).collect();
                classify(plus, &lens, &g.concat(), lens.iter().sum(), &ctx).is_some()
            };
            let mut keep = groups.len();
            if !matches(&groups) {
                while keep > 1 && spaced[keep - 2] {
                    keep -= 1;
                    if matches(&groups[..keep]) {
                        groups.truncate(keep);
                        end = ends[keep - 1];
                        break;
                    }
                }
            }
        }
        let next_bad = end < n && {
            let q = chars[end];
            q.is_ascii_alphanumeric()
                || q == '%'
                || ((q == '.' || q == ',' || q == ':')
                    && end + 1 < n
                    && chars[end + 1].is_ascii_digit())
        };
        i = end.max(i + 1);
        if prev_bad || next_bad {
            continue;
        }
        let lens: Vec<usize> = groups.iter().map(|g| g.chars().count()).collect();
        let digits: String = groups.concat();
        let total = digits.chars().count();
        let ctx = before(chars, start, 20);
        let span = &chars[start..end];
        let label = classify(plus, &lens, &digits, total, &ctx);
        let kind = match label {
            Some("[주민·법인번호]") => "rrn",
            Some("[휴대폰]") => "phone",
            Some("[개인사업자]") => "biz",
            Some("[카드번호]") => "card",
            Some("[계좌번호]") => "account",
            Some("[운전면허번호]") => "driver",
            _ => "other",
        };
        let text = match label {
            Some("[주민·법인번호]") => {
                // 900101-1234568 -> 900101-1******, 8501012345675 -> 850101-2******
                let d: Vec<char> = digits.chars().collect();
                let head: String = d[..6].iter().collect();
                format!("{head}-{}******", d[6])
            }
            Some("[휴대폰]") => {
                // +82 10-… keeps 8210, +82 010-… keeps 82010
                let trunk = plus
                    && digits
                        .strip_prefix("82")
                        .is_some_and(|r| r.starts_with('0'));
                star_middle(
                    span,
                    if trunk {
                        5
                    } else if plus {
                        4
                    } else {
                        3
                    },
                    4,
                )
            }
            Some("[개인사업자]") => star_middle(span, 3, 2),
            Some(l) => l.to_string(),
            None => continue,
        };
        hits.push(Hit {
            start,
            end,
            text,
            kind,
        });
    }
}

/// Keep the first `head` and last `tail` digits, star the rest, keep separators.
fn star_middle(span: &[char], head: usize, tail: usize) -> String {
    let total = span
        .iter()
        .filter(|c| c.is_ascii_digit() || **c == '*')
        .count();
    let mut seen = 0;
    span.iter()
        .map(|&c| {
            if c.is_ascii_digit() || c == '*' {
                seen += 1;
                if seen > head && seen <= total - tail {
                    '*'
                } else {
                    c
                }
            } else {
                c
            }
        })
        .collect()
}

fn classify(plus: bool, lens: &[usize], d: &str, total: usize, ctx: &str) -> Option<&'static str> {
    let mobile = |s: &str| s.len() >= 3 && s.starts_with("01") && "016789".contains(&s[2..3]);
    if plus {
        // +82 010-… (the trunk 0 kept after the country code) is written as often as +82 10-…
        let after = d.strip_prefix("82")?;
        let rest = if after.starts_with('0') {
            after.to_string()
        } else {
            format!("0{after}")
        };
        return if mobile(&rest) {
            Some("[휴대폰]")
        } else {
            None
        };
    }
    if lens == [6, 7] || lens == [13] {
        return Some("[주민·법인번호]");
    }
    if mobile(d) && (total == 10 || total == 11) && (lens.len() == 1 || lens.len() == 3) {
        return Some("[휴대폰]");
    }
    // After an account word an account number may be one run of digits or start with 0;
    // a business number (3-2-5) keeps its own rule below.
    if lens != [3, 2, 5]
        && lens.len() <= 4
        && (10..=15).contains(&total)
        && has_any(ctx, &ACCOUNT_WORDS)
    {
        return Some("[계좌번호]");
    }
    if d.starts_with('0') && (9..=11).contains(&total) && lens.len() <= 3 {
        return None; // landline: company public number
    }
    if lens == [4, 4, 4, 4] || lens == [16] {
        return Some("[카드번호]");
    }
    if lens == [2, 2, 6, 2] {
        return Some("[운전면허번호]");
    }
    if lens == [3, 2, 5] || (lens == [10] && ctx.contains("사업자")) {
        // middle code 80~88: corporation or non-profit (public), others: sole proprietor
        let code: u32 = d[3..5].parse().unwrap_or(0);
        return if (80..=88).contains(&code) {
            None
        } else {
            Some("[개인사업자]")
        };
    }
    None
}

fn passports(chars: &[char], hits: &mut Vec<Hit>) {
    let n = chars.len();
    for i in 0..n {
        if !chars[i].is_ascii_uppercase() || i + 9 > n {
            continue;
        }
        if i > 0 && chars[i - 1].is_alphanumeric() {
            continue;
        }
        if !chars[i + 1..i + 9].iter().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if i + 9 < n && chars[i + 9].is_alphanumeric() {
            continue;
        }
        if has_any(&before(chars, i, 15), &PASSPORT_WORDS) {
            hits.push(Hit {
                start: i,
                end: i + 9,
                text: "[여권번호]".into(),
                kind: "passport",
            });
        }
    }
}

/// 홍길동 → 홍*동, 김철 → 김*, 남궁민수 → 남궁*수, 김수한무 → 김**무
pub fn mask_name(name: &str) -> String {
    let cs: Vec<char> = name.chars().collect();
    let head = if cs.len() >= 4 && COMPOUND.iter().any(|c| name.starts_with(c)) {
        2
    } else {
        1
    };
    match cs.len() {
        0 | 1 => name.to_string(),
        2 => format!("{}*", cs[0]),
        _ => {
            let mut out: String = cs[..head].iter().collect();
            out.push_str(&"*".repeat(cs.len() - head - 1));
            out.push(cs[cs.len() - 1]);
            out
        }
    }
}

fn looks_like_surname(tok: &str) -> bool {
    COMPOUND.iter().any(|c| tok.starts_with(c))
        || tok.chars().next().is_some_and(|c| SURNAMES.contains(c))
}

/// An ordinary word, with or without what follows it. 은, 이 and 라 also end given names (반영은 may be 반 + 영은),
/// so after a two-syllable word they count only behind a syllable that does not begin a given name (정답은, 장치라).
fn ordinary(tok: &str) -> bool {
    static KNOWN: LazyLock<(HashSet<&str>, HashSet<&str>, Vec<&str>)> = LazyLock::new(|| {
        (
            WORDS.split_whitespace().collect(),
            WHOLE.split_whitespace().collect(),
            ENDINGS.split_whitespace().collect(),
        )
    });
    let (words, whole, endings) = &*KNOWN;
    // 이사 with 님 is itself a title, however much it looks like a name.
    if words.contains(tok) || whole.contains(tok) || tok.strip_suffix("님") == Some("이사") {
        return true;
    }
    if endings
        .iter()
        .any(|e| tok.strip_suffix(e).is_some_and(|w| words.contains(w)))
    {
        return true;
    }
    [
        (
            '은',
            "답본환식항택책출록법침름금늘번건점행업품급달역작합격델문권청턱",
        ),
        ('이', "답본환식항택책출록법침름늘번점행업품급역작격델"),
        ('라', "치계스개"),
    ]
    .iter()
    .any(|(end, safe)| {
        tok.strip_suffix(*end).is_some_and(|w| {
            words.contains(w)
                && (w.chars().count() > 2 || w.chars().last().is_some_and(|c| safe.contains(c)))
        })
    })
}

fn names(chars: &[char], hits: &mut Vec<Hit>) {
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if !is_hangul(chars[i]) || (i > 0 && is_hangul(chars[i - 1])) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && is_hangul(chars[j]) {
            j += 1;
        }
        let run: String = chars[i..j].iter().collect();
        let (tok, attached) = match run.strip_suffix('님').or_else(|| run.strip_suffix('씨')) {
            Some(t) if t.chars().count() >= 2 => (t.to_string(), true),
            _ => (run.clone(), false),
        };
        let len = tok.chars().count();
        let tok_end = i + len;
        let mut k = j;
        while k < n && chars[k] == ' ' {
            k += 1;
        }
        let after: String = chars[k..n.min(k + 4)].iter().collect();
        let titled = attached || (k > j && TITLES.iter().any(|t| after.starts_with(t)));
        let label_before = NAME_LABELS.iter().any(|l| before(chars, i, 6).contains(l));
        let org = ORG_ENDS.iter().any(|e| tok.ends_with(e));
        // A title on its own (부장님, 차장님) is not a name even though it starts with a surname.
        let title = TITLES.contains(&tok.as_str());
        if (2..=4).contains(&len)
            && looks_like_surname(&tok)
            && !org
            && !title
            // 님 or 씨 on the word itself, or a label before it, says that it is a name.
            && (attached || label_before || (titled && !ordinary(&tok)))
        {
            hits.push(Hit {
                start: i,
                end: tok_end,
                text: mask_name(&tok),
                kind: "name",
            });
        }
        i = j;
    }
}

/// Where the cells of a table sit: columns, then the bytes of what the cell holds.
type Row = Vec<(Range<usize>, Range<usize>)>;

/// The rows of every table in the text, both tags and lines with bars. A cell that spans
/// columns or rows keeps the cells after it in their own column.
fn tables(text: &str) -> Vec<Vec<Row>> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<(/?)(table|tr|td|th)\b([^>\n]{0,200})>").expect("table tag pattern")
    });
    static SPAN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(col|row)span\s*=\s*["']?(\d{1,3})"#).expect("span pattern")
    });
    let mut all = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    // Rows that a cell from above still covers, by column.
    let mut covered: Vec<usize> = Vec::new();
    let mut col = 0;
    let mut open: Option<(Range<usize>, usize)> = None;
    for tag in TAG.captures_iter(text) {
        let whole = tag.get(0).expect("tag");
        let closing = !tag[1].is_empty();
        match tag[2].to_ascii_lowercase().as_str() {
            "table" => {
                all.push(std::mem::take(&mut rows));
                covered.clear();
                open = None;
            }
            "tr" if !closing => {
                rows.push(Row::new());
                col = 0;
            }
            "tr" => {
                for left in covered.iter_mut().skip(col) {
                    *left = left.saturating_sub(1);
                }
            }
            _ if closing => {
                if let (Some((at, start)), Some(row)) = (open.take(), rows.last_mut()) {
                    row.push((at, start..whole.start()));
                }
            }
            _ => {
                while covered.get(col).is_some_and(|&left| left > 0) {
                    covered[col] -= 1;
                    col += 1;
                }
                let (mut wide, mut tall) = (1, 1);
                for span in SPAN.captures_iter(&tag[3]) {
                    let n = span[2].parse::<usize>().unwrap_or(1).max(1);
                    if span[1].eq_ignore_ascii_case("col") {
                        wide = n;
                    } else {
                        tall = n;
                    }
                }
                open = Some((col..col + wide, whole.end()));
                if covered.len() < col + wide {
                    covered.resize(col + wide, 0);
                }
                covered[col..col + wide].fill(tall - 1);
                col += wide;
            }
        }
    }
    all.push(std::mem::take(&mut rows));
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if line.matches('|').count() >= 2 {
            let mut row = Row::new();
            let mut at = start;
            for (i, cell) in line.split('|').enumerate() {
                row.push((i..i + 1, at..at + cell.len()));
                at += cell.len() + 1;
            }
            rows.push(row);
        } else if !rows.is_empty() {
            all.push(std::mem::take(&mut rows));
        }
        start += line.len();
    }
    all.push(rows);
    all
}

/// What may stand between a label and its value: spaces, marks, a short note in
/// brackets and the tags of a table cell, but not the end of a row.
const LABEL_GAP: &str = r"(?:[\s:：|*_•▪·'\x22=,\\]|\([^)\d\n]{0,12}\)|</?(?:t[dh]|br|p|b|u|em|div|span|strong)\b[^>\n]{0,80}>){0,40}";

const DATE: &str =
    r"(?:\d{4}|\d{2})\s*[.\-/년]\s*\d{1,2}\s*[.\-/월]\s*\d{1,2}(?:\s*일)?|\d{8}|\d{6}";

/// A birth date after its label or under it in a table, the unit of a building, and the address of a person:
/// one whose label says it is a home, or a plain 주소 within 80 letters of a birth date
/// or a resident number. An address that names a company's seat stays.
fn birth_and_address(text: &str, chars: &[char], hits: &mut Vec<Hit>) {
    static BIRTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"생\s*년\s*월\s*일{LABEL_GAP}({DATE})")).expect("birth pattern")
    });
    static BIRTH_LABEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"생\s*년\s*월\s*일").expect("birth label pattern"));
    static ANY_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(DATE).expect("date pattern"));
    static UNIT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\d{1,4}\s*동\s*\d{1,4}\s*호").expect("unit pattern"));
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"((?:주거지|거주지|자택)(?:\s*주\s*소)?|주\s*소){LABEL_GAP}([^\n<|•]{{4,80}})"
        ))
        .expect("address pattern")
    });
    static NEXT_ITEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"연락처|전화|휴대|핸드폰|이메일|E-?mail|성\s*명|생\s*년|주민|계좌")
            .expect("item pattern")
    });
    const PLACE: [&str; 9] = ["시", "도", "구", "군", "읍", "면", "동", "로", "길"];
    const SEAT: [&str; 7] = ["본점", "본사", "사업장", "회사", "법인", "사무소", "소재"];

    // Byte offsets of the text to letter offsets.
    let mut at = vec![0; text.len() + 1];
    for (i, (b, c)) in text.char_indices().enumerate() {
        at[b..b + c.len_utf8()].fill(i);
    }
    at[text.len()] = chars.len();
    let is = |i: usize, f: fn(&char) -> bool| chars.get(i).is_some_and(f);

    let mut people: Vec<usize> = hits
        .iter()
        .filter(|h| {
            h.text.ends_with("******")
                && h.text.chars().nth(6) == Some('-')
                && !before(chars, h.start, 20).contains("법인")
        })
        .map(|h| h.start)
        .collect();
    let mut dates: Vec<_> = BIRTH
        .captures_iter(text)
        .map(|found| found.get(1).expect("birth group").range())
        .collect();
    if BIRTH_LABEL.is_match(text) {
        for rows in tables(text) {
            let mut birth: Vec<usize> = Vec::new();
            for (cols, cell) in rows.iter().flatten() {
                let held = &text[cell.clone()];
                // A cell that is the label, or ends with it, heads the cells under it.
                let heads = BIRTH_LABEL.find_iter(held).last().is_some_and(|label| {
                    held[label.end()..].trim().is_empty()
                        || held.chars().count() <= 30 && !held.chars().any(|c| c.is_ascii_digit())
                });
                if heads {
                    birth.extend(cols.clone());
                } else if birth.iter().any(|col| cols.contains(col))
                    && let Some(date) = ANY_DATE.find(held)
                {
                    dates.push(cell.start + date.start()..cell.start + date.end());
                }
            }
        }
    }
    for date in dates {
        let (start, end) = (at[date.start], at[date.end]);
        if is(end, char::is_ascii_digit) || (start > 0 && chars[start - 1].is_ascii_digit()) {
            continue;
        }
        people.push(start);
        hits.push(Hit {
            start,
            end,
            text: "[생년월일]".into(),
            kind: "birth",
        });
    }
    for found in UNIT.find_iter(text) {
        let (start, end) = (at[found.start()], at[found.end()]);
        if (start > 0 && chars[start - 1].is_ascii_alphanumeric())
            || is(end, |c| "기선차점".contains(*c))
        {
            continue;
        }
        hits.push(Hit {
            start,
            end,
            text: "[상세주소]".into(),
            kind: "address",
        });
    }
    for found in ADDRESS.captures_iter(text) {
        let label = found.get(1).expect("label group");
        let value = found.get(2).expect("value group");
        let label_at = at[label.start()];
        let home = has_any(label.as_str(), &["주거지", "거주지", "자택"]);
        let near = people.iter().any(|&p| p.abs_diff(label_at) <= 80);
        let seat = has_any(&before(chars, label_at, 6), &SEAT)
            || has_any(&text[label.end()..value.start()], &SEAT);
        if !(home || near) || seat {
            continue;
        }
        let whole = value.as_str();
        let cut = NEXT_ITEM.find(whole).map_or(whole.len(), |m| m.start());
        let address = whole[..cut].trim_end();
        if !address.chars().any(|c| c.is_ascii_digit()) || !has_any(address, &PLACE) {
            continue;
        }
        hits.push(Hit {
            start: at[value.start()],
            end: at[value.start() + address.len()],
            text: "[주소]".into(),
            kind: "address",
        });
    }
}

#[cfg(test)]
fn mask(text: &str) -> String {
    mask_counted(text).0
}

/// Masked text and how many items of each kind were masked.
pub fn mask_counted(text: &str) -> (String, std::collections::BTreeMap<&'static str, usize>) {
    let mut counts = std::collections::BTreeMap::new();
    let chars: Vec<char> = text.chars().collect();
    let mut hits = Vec::new();
    emails(&chars, &mut hits);
    numbers(&chars, &mut hits);
    passports(&chars, &mut hits);
    names(&chars, &mut hits);
    birth_and_address(text, &chars, &mut hits);
    hits.sort_by_key(|h| (h.start, std::cmp::Reverse(h.end)));
    let mut out = String::new();
    let mut pos = 0;
    for h in hits {
        if h.start < pos {
            continue;
        }
        out.extend(&chars[pos..h.start]);
        out.push_str(&h.text);
        *counts.entry(h.kind).or_insert(0) += 1;
        pos = h.end;
    }
    out.extend(&chars[pos..]);
    (out, counts)
}

/// Keys that name where a result came from. They stay as written so the
/// original can still be opened; every other string in the result is masked.
const SOURCE_KEYS: [&str; 7] = [
    "path",
    "library",
    "sha256",
    "record_id",
    "indexed_at",
    "root",
    "name",
];

/// Mask every string in a command result except source keys, and record how many
/// items were masked under `"redacted"` when there were any.
pub fn value(output: &mut serde_json::Value) {
    fn walk(v: &mut serde_json::Value, total: &mut usize) {
        match v {
            serde_json::Value::String(s) => {
                let (masked, counts) = mask_counted(s);
                *total += counts.values().sum::<usize>();
                *s = masked;
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(|i| walk(i, total)),
            serde_json::Value::Object(map) => {
                for (k, item) in map.iter_mut() {
                    if !SOURCE_KEYS.contains(&k.as_str()) {
                        walk(item, total);
                    }
                }
            }
            _ => {}
        }
    }
    let mut total = 0;
    walk(output, &mut total);
    if total > 0
        && let Some(map) = output.as_object_mut()
    {
        map.insert("redacted".into(), serde_json::json!(total));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MASKED: [(&str, &str); 42] = [
        ("Mobile +82 010-1234-5678 로", "Mobile +82 010-****-5678 로"),
        (
            "연락처 010-1234-5678 9시 통화",
            "연락처 010-****-5678 9시 통화",
        ),
        (
            "연락처는 **010-1234-5678**입니다",
            "연락처는 **010-****-5678**입니다",
        ),
        ("이미 가린 010****5678", "이미 가린 010****5678"),
        ("줄바꿈\\n010-1234-5678", "줄바꿈\\n010-****-5678"),
        ("메일\\nhong@example.com", "메일\\n[이메일]"),
        ("휴대폰010-1234-5678/메일", "휴대폰010-****-5678/메일"),
        ("연락처01012345678로 연락", "연락처010****5678로 연락"),
        ("주민등록번호:900101-1234568", "주민등록번호:900101-1******"),
        ("사업자등록번호 123-45-67890", "사업자등록번호 123-**-***90"),
        (
            "사업자번호 1234567890 로 등록",
            "사업자번호 123*****90 로 등록",
        ),
        (
            "대표 주민번호 900101-1234568 입니다",
            "대표 주민번호 900101-1****** 입니다",
        ),
        (
            "주민등록번호: 8501012345675",
            "주민등록번호: 850101-2******",
        ),
        ("주민번호 850101 - 2345675", "주민번호 850101-2******"),
        (
            "2021년생 아이 210315-3456789",
            "2021년생 아이 210315-3******",
        ),
        (
            "외국인등록번호 950505-5123456",
            "외국인등록번호 950505-5******",
        ),
        ("외국인 010203-6123457", "외국인 010203-6******"),
        ("가린 번호 900101-1******", "가린 번호 900101-1******"),
        ("법인등록번호 110111-0123456", "법인등록번호 110111-0******"),
        ("법인번호 1101110123456", "법인번호 110111-0******"),
        ("휴대폰 010-1234-5678", "휴대폰 010-****-5678"),
        ("연락처 01012345678", "연락처 010****5678"),
        ("+82 10-1234-5678 로 연락", "+82 10-****-5678 로 연락"),
        ("카드 1234-5678-9012-3456", "카드 [카드번호]"),
        ("카드번호 1234 5678 9012 3456", "카드번호 [카드번호]"),
        ("계좌 110-123-456789 (신한)", "계좌 [계좌번호] (신한)"),
        ("국민은행 123456-01-234567", "국민은행 [계좌번호]"),
        ("입금 계좌 1002-123-456789", "입금 계좌 [계좌번호]"),
        (
            "입금 계좌번호 | 12345678901234 |",
            "입금 계좌번호 | [계좌번호] |",
        ),
        ("계좌 01234567890 (기업)", "계좌 [계좌번호] (기업)"),
        ("은행 계좌 012-345-678901", "은행 계좌 [계좌번호]"),
        ("메일 hong.gildong@example.co.kr", "메일 [이메일]"),
        ("e-mail: a_b+c@test.com", "e-mail: [이메일]"),
        ("여권번호 M12345678", "여권번호 [여권번호]"),
        ("운전면허 11-12-345678-90", "운전면허 [운전면허번호]"),
        ("홍길동 대표(010-9876-5432)", "홍*동 대표(010-****-5432)"),
        ("박서윤 대표님께 보고", "박*윤 대표님께 보고"),
        ("담당자 홍길동 매니저", "담당자 홍*동 매니저"),
        ("성명: 김철수", "성명: 김*수"),
        ("남궁민수 이사", "남궁*수 이사"),
        ("이영 팀장", "이* 팀장"),
        ("홍길동님 안녕하세요", "홍*동님 안녕하세요"),
    ];

    const KEPT: [&str; 30] = [
        "발급번호 1234-5678-123456",
        "승인번호 12345678-12345678-1234",
        "문서번호 12345678901234",
        "차장님께 보고드립니다",
        "부장님 확인 부탁",
        "사장님 말씀 이사 선임",
        "법인 사업자번호123-86-45678",
        "총 2026년11월24일",
        "법인 사업자번호 123-86-45678",
        "비영리 사업자 123-82-45678",
        "작성일 2026-11-24",
        "기간 240101-240131 동안",
        "투자금 1,234,567,890원",
        "지분율 12.34%",
        "공고번호 2026-0123",
        "시리즈A 3,000,000,000원 유치",
        "버전 1.2.3-456",
        "문서번호 CX-2026-11-0042",
        "우편번호 06236",
        "주식수 120,000주",
        "ISBN 979-11-1234-567-8",
        "회의 14:30-16:00",
        "사업비 2억 5천만원",
        "특허 10-2345678",
        "IP 203.0.113.7",
        "대표전화 02-345-6789",
        "문의 info@example.com",
        "삼성전자 대표 발표",
        "대표이사 선임 안건",
        "투자 심사역 회의",
    ];

    #[test]
    fn masks_personal_data() {
        let mut bad = Vec::new();
        for (input, want) in MASKED {
            let got = mask(input);
            if got != want {
                bad.push(format!("{input} => {got} (want {want})"));
            }
        }
        assert!(
            bad.is_empty(),
            "{} of {} wrong:\n{}",
            bad.len(),
            MASKED.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn keeps_public_and_ordinary_text() {
        let mut bad = Vec::new();
        for input in KEPT {
            let got = mask(input);
            if got != input {
                bad.push(format!("{input} => {got}"));
            }
        }
        assert!(
            bad.is_empty(),
            "{} of {} changed:\n{}",
            bad.len(),
            KEPT.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn a_birth_date_and_a_home_address_are_masked() {
        let cases = [
            ("생년월일: 1994년1월13일 이고", "생년월일: [생년월일] 이고"),
            ("생년월일(사번) | 1988.02.03", "생년월일(사번) | [생년월일]"),
            ("생 년 월 일 : 88. 2. 3.", "생 년 월 일 : [생년월일]."),
            (
                r#"<td>생년월일</td><td colspan="9">1988. 02. 03</td>"#,
                r#"<td>생년월일</td><td colspan="9">[생년월일]</td>"#,
            ),
            ("생년월일 911202 입사", "생년월일 [생년월일] 입사"),
            ("생년월일 911202-1234567", "생년월일 911202-1******"),
            (
                "서울시 가나구 다라로 47, 1405동 302호(중동)",
                "서울시 가나구 다라로 47, [상세주소](중동)",
            ),
            (
                "거주지: 서울시 가나구 다라로3길 4 연락처 010-1234-5678",
                "거주지: [주소] 연락처 010-****-5678",
            ),
            (
                "<td>거주지 주소</td><td>경기도 가나시 다라로22</td>",
                "<td>거주지 주소</td><td>[주소]</td>",
            ),
            (
                "성명: 홍길동\n생년월일: 1988.02.03\n주 소: 서울시 가나구 다라로 12\n",
                "성명: 홍*동\n생년월일: [생년월일]\n주 소: [주소]\n",
            ),
            (
                "주소: 경기도 가나시 다라동 12-3\n주민등록번호: 880203-1234567",
                "주소: [주소]\n주민등록번호: 880203-1******",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(mask(input), want);
        }
        // A list of people: the label heads a column, and only that column is masked.
        assert_eq!(
            mask(concat!(
                r#"<table><tr><th rowspan="2">성명</th><th colspan="2">기간</th><th>생년월일</th></tr>"#,
                "<tr><td>2020.01.02</td><td>2021.01.02</td><td>1988.02.03</td></tr>",
                "<tr><td>갑</td><td>2020.01.02</td><td>2021.01.02</td><td>880203</td></tr></table>",
                "<table><tr><td>1</td><td>2</td><td>3</td><td>2024.05.06</td></tr></table>"
            )),
            concat!(
                r#"<table><tr><th rowspan="2">성명</th><th colspan="2">기간</th><th>생년월일</th></tr>"#,
                "<tr><td>2020.01.02</td><td>2021.01.02</td><td>[생년월일]</td></tr>",
                "<tr><td>갑</td><td>2020.01.02</td><td>2021.01.02</td><td>[생년월일]</td></tr></table>",
                "<table><tr><td>1</td><td>2</td><td>3</td><td>2024.05.06</td></tr></table>"
            )
        );
        // A certificate: the label ends the cell above the date, or spans its column.
        assert_eq!(
            mask(
                "<tr><td>금액</td><td>등록일 2023년 08월 02일 생년월일</td></tr>\n<tr><td>갑</td><td>1988년 02월03일</td></tr>"
            ),
            "<tr><td>금액</td><td>등록일 2023년 08월 02일 생년월일</td></tr>\n<tr><td>갑</td><td>[생년월일]</td></tr>"
        );
        assert_eq!(
            mask(
                r#"<tr><td colspan="2">생년월일</td></tr><tr><td>갑</td><td>1988년 02월03일</td></tr>"#
            ),
            r#"<tr><td colspan="2">생년월일</td></tr><tr><td>갑</td><td>[생년월일]</td></tr>"#
        );
        assert_eq!(
            mask(
                "| 이름 | 생년월일 | 입사일 |\n| --- | --- | --- |\n| 갑 | 1988-02-03 | 2020-01-02 |\n\n| 가 | 2024-01-02 |\n"
            ),
            "| 이름 | 생년월일 | 입사일 |\n| --- | --- | --- |\n| 갑 | [생년월일] | 2020-01-02 |\n\n| 가 | 2024-01-02 |\n"
        );
        for kept in [
            "주소: 서울시 가나구 다라로 45, 3층\n대표이사: 홍길동",
            "주소: 서울시 가나구 다라로 45\n법인등록번호: 110111-0******",
            "본점 주소: 서울시 가나구 다라로 45\n생년월일: [생년월일]",
            "계약일 2026.12.30",
            "생년월일 또는 사업자번호: 123-86-45678",
            "제1동 2호기 점검",
            "이메일 주소: info@example.com",
        ] {
            assert_eq!(mask(kept), kept);
        }
        // A company's own address stays beside the birth date of its head.
        assert_eq!(
            mask("본사 주소: 서울시 가나구 다라로 45\n생년월일: 1988.02.03"),
            "본사 주소: 서울시 가나구 다라로 45\n생년월일: [생년월일]"
        );
    }

    /// Real sentences: the word before a title was starred (정*해 대표님, 구*는 대표님).
    #[test]
    fn ordinary_words_before_a_title_stay_and_names_there_do_not() {
        for kept in [
            "절차를 정리해 대표님 선택만 남깁니다",
            "실제 구매는 대표님 승인 후 진행",
            "준비안이 정리되어 대표님 결정 시",
            "문서는 대표님이 고르신다",
            "정답은 대표님께 여쭙는다",
            "반드시 대표님 확인 뒤",
            "중요한 장치라 대표님이 정한다",
            "서비스 선택은 대표님 몫",
        ] {
            assert_eq!(mask(kept), kept);
        }
        for (input, want) in [
            (
                "정리해 대표님과 홍길동 대표님",
                "정리해 대표님과 홍*동 대표님",
            ),
            // These may be a surname and a given name, so they are masked as before.
            ("반영은 대표", "반*은 대표"),
            ("정보라 팀장", "정*라 팀장"),
            ("고정은 이사", "고*은 이사"),
            ("이유 대표", "이* 대표"),
            // The word itself carries 님, or a label says that it is a name.
            ("이동님", "이*님"),
            ("성명: 정리", "성명: 정*"),
            ("김종만의 대표", "김**의 대표"),
        ] {
            assert_eq!(mask(input), want);
        }
    }

    #[test]
    fn name_middle_is_starred() {
        assert_eq!(mask_name("홍길동"), "홍*동");
        assert_eq!(mask_name("김철"), "김*");
        assert_eq!(mask_name("남궁민수"), "남궁*수");
        assert_eq!(mask_name("김수한무"), "김**무");
    }

    #[test]
    fn a_result_is_masked_except_where_it_came_from() {
        let mut v = serde_json::json!({"library":"main","path":"people/홍길동 대표.md",
            "text":"홍길동 대표 010-1234-5678","hits":[{"path":"a.md","snippet":"900101-1234568"}]});
        value(&mut v);
        assert_eq!(v["path"], "people/홍길동 대표.md");
        assert_eq!(v["text"], "홍*동 대표 010-****-5678");
        assert_eq!(v["hits"][0]["snippet"], "900101-1******");
        assert_eq!(v["redacted"], 3);
    }
}
