# 베네딕트 도서관 · Benedict

**에이전트와 페르소나를 위한 나의 도서관을 만듭니다.**

[English](README.md) · [도서관 운영 방법](docs/method.ko.md) · [에이전트 사용법](docs/agent-usage.md) · [변경 기록](CHANGELOG.md)

## 한 줄로 설치하기

도커·파이썬·관리자 권한 없이 설치합니다. 설치기는 내려받은 파일을 릴리스의 SHA256SUMS로 확인합니다.

**윈도우** (PowerShell, WSL 없이)

```powershell
cd 내-프로젝트
irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex
```

**리눅스 · 맥** — 에이전트가 지난 결정을 알아야 할 프로젝트 폴더 안에서

```bash
cd 내-프로젝트
curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh
```

**그다음** 새 터미널에서(방은 이미 켜져 있습니다):

```bash
benedict search 낱말       # 프로젝트의 지난 결정 찾기
benedict read 경로         # 검색이 알려 준 원문 읽기
```

- **내 프로젝트가 곧 도서관:** 설치기가 먼저 묻고, 그러라고 하면 그 폴더의 `.md`·`.txt` 글이 첫 검색부터 나옵니다. 깃이 무시하는 파일은 빠지고, 폴더는 읽기만 합니다. 글을 고치면 방이 따라가고, 다른 폴더로 하려면 `--folder 폴더`(윈도우는 `$env:BENEDICT_FOLDER`)를 씁니다.
- **에이전트에게 맡기기:** "이 프로젝트에 베네딕트를 설치해 줘"라고 하면 [install.md](install.md)를 따릅니다. 이 한 줄 설치로 하고, 도커 설치는 원할 때만 씁니다.
- **클로드 코드·코덱스:** 리눅스·맥에서는 설치기가 플러그인을 넣어 대화 첫머리에 도서관이, 질문마다 앞선 답과 가까운 문장이 함께 옵니다. 이 글은 질문과 같이 에이전트를 돌리는 회사(앤트로픽·오픈에이아이)의 서버로 갑니다(코덱스는 `/hooks`에서 승인해야 돕니다). 빼려면 `--no-hooks`. [훅 안내](docs/hooks.md)
- **낱말 검색과 임베딩 검색:** 설치기가 내 컴퓨터 안에 작은 임베딩 서버도 둡니다(한 번 340MB 내려받고, 방이 도는 동안 메모리 0.5~0.7GB). 다른 말이나 다른 언어로 쓴 글도 찾습니다. 낱말 검색은 바로 되고 임베딩 검색은 뒤에서 차츰 채워집니다. 빼려면 `--semantic off`(윈도우는 먼저 `$env:BENEDICT_SEMANTIC='off'`). [임베딩 안내](docs/embedding.ko.md)
- **아직 글이 없다면 예제 도서관:** 리눅스·맥은 줄 끝을 `sh -s -- --start example`로, 윈도우는 먼저 `$env:BENEDICT_START='example'`을 실행합니다.
- **사서가 방 곁에서 돕니다**(리눅스·맥): 하루 한 번 색인을 새로 하고, 끊어진 링크처럼 도서관이 손볼 일을 찾습니다. 빼려면 `--librarian off`를 붙입니다.
- **방은 저절로 켜집니다:** 설치 때와 로그인할 때마다 켜집니다. 직접 켜려면(`benedict room serve`) `--no-autostart`를 붙입니다(윈도우는 먼저 `$env:BENEDICT_AUTOSTART='0'`). 컨테이너처럼 계정에 systemd가 없으면 직접 켜라고 알려 줍니다.
- **도서관 하나 더:** `--name work`(윈도우 `-Name work`)로 다시 실행합니다.
- **여러 사람·에이전트가 함께 쓸 때:** `--shared`(`-Shared`)로 설치하면 방이 운영체제 샌드박스 안에서 돕니다. [입구 안내](docs/gate.md)
- **지우기:** `--uninstall`(`-Uninstall`). 도서관 폴더는 남깁니다.

![수도원 도서관에서 두 에이전트가 펼친 책을 건넵니다.](docs/benedict-library.jpg)

## 왜 도서관인가

- **일은 한 세션보다 오래갑니다.** 파일은 결과만 보여 주고, 왜 그렇게 했는지·어디까지 확인했는지·무엇이 남았는지는 보여 주지 않습니다.
- **위키와 스킬은 따로 쌓입니다.** 위키에서 오류를 고쳐도 다른 에이전트는 어제의 스킬을 따릅니다.
- **베네딕트는 둘을 내 도서관 한 곳에 둡니다.** 모델이 바뀌어도 다음 에이전트가 앞선 결정과 근거를 찾아 남은 질문부터 이어 갑니다.
- **이름**은 누르시아의 베네딕토에게서 빌렸습니다. 『수도규칙』은 정해진 시간에 책을 읽게 하고, 중요한 결정 전에 가장 젊은 수도자의 의견도 들었습니다. [『수도규칙』 3장](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-03/) · [48장](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-48/) · [장크트갈렌 수도원 도서관](https://www.stiftsbezirk.ch/en/stiftsbibliothek/history)

## 도서관을 쓰면 무엇이 달라지나요?

한 팀이 도서관에 기록해 둔 결정이 답인 질문 16개를, 도서관을 쓰게 해서 3번, 도서관 없이(프로젝트 파일, `grep`, 팀 서버 SSH, 웹) 3번 답하게 했습니다. 어느 방식의 답인지 모르는 채점자가 실행 전에 정해 둔 채점표로 매겼습니다.

![도서관을 쓴 에이전트는 100점 만점에 91.7점, 답 하나에 65초가 걸렸고, 도서관 없이는 56.6점, 240초가 걸렸습니다.](docs/ab-summary.ko.svg)

- **점수:** 도서관을 쓰면 91.7점, 없으면 56.6점입니다.
- **시간:** 240초 대신 65초가 걸려, 1분에 얻는 점수가 약 6배입니다.
- **질문별:** 16개 중 12개에서 더 높았고 2개는 같았습니다.

![질문별 점수. 도서관을 쓸 때와 도서관 없이 답할 때를 점수 차가 큰 순서로 보여 줍니다.](docs/ab-by-question.ko.svg)

**실제 일에서 앞선 결정 (0.5.20).** 한 팀의 책임자가 앞선 세션에서 내린 결정 62개를 골랐습니다. 모두 책임자가 에이전트의 추천을 고르지 않았고, 틀리게 짐작하면 피해가 큰 결정입니다. 새 에이전트에게 같은 상황과 보기를 주고 책임자가 무엇을 고를지 고르게 했습니다. 도서관을 쓰게 해서 한 번, 도서관과 세션 기록 없이 한 번 돌렸습니다. 기록된 결정을 함께 준 세 번째 실행으로 사례마다 답할 수 있는지 확인했습니다. 모델은 Claude Opus 5.5이고 사례마다 한 번씩 돌렸습니다.

- **맞힘:** 도서관을 쓰면 62개 중 54개(87%), 없으면 21개(34%)입니다.
- **갈린 사례:** 한쪽만 맞힌 35개 중 34개가 도서관 쪽이었습니다(부호 검정, p ≈ 1×10⁻⁹).
- **확인:** 결정을 함께 주면 62개 모두 맞혔습니다.

## 도서관 구조

![베네딕트 구조도. 서가의 원본을 네 실에서 이용하고, 각 실의 작업은 메모리와 데이터베이스에 기록합니다. 사서가 위키를 정리하고 전령이 외부 작업과 결과를 전달합니다.](docs/architecture.ko.svg)

- **서가:** 원본을 읽기 전용으로 연결합니다.
- **네 실:** 검색실·열람실·회의실·사서실. 실마다 작업을 메모리와 서가의 날짜별 기록에 남깁니다.
- **사서:** 문서마다 서지 레코드를 데이터베이스에 쓰고, 정리한 지식을 위키에 둡니다.
- **전령:** 외부 작업을 맡아 실행하고(`room dispatch`), 다음 세션이 회신을 읽습니다(`room responses`). [전령 안내(영문)](docs/courier.md)

## 에이전트는 여기서 어떻게 일하나요?

1. **먼저 했던 일을 찾습니다.** 검색실에서 결정과 스킬을 찾고, 열람실에서 원본을 읽어 그때의 조건이 지금도 맞는지 봅니다.
2. **같은 근거를 놓고 함께 판단합니다.** 회의실에 질문과 원본을 한 번 올리고, 각자 무엇을 보았고 왜 그렇게 판단했는지 남깁니다.
3. **다음 사람이 시작할 자리를 남깁니다.** 결정·이유·원본 위치·남은 질문을 서류철에 남기고, 검증된 종합은 `benedict file --id 기록번호 --as concept`로 백과사전에 올립니다.

- **중앙에서 시작해 나눕니다:** 내 중앙도서관 하나에서 시작해 프로젝트·분야마다 도서관을 따로 세우고, 누가 어느 도서관을 열람할지 정합니다. [도서관 운영 방법](docs/method.ko.md) · [보안 안내](SECURITY.md)

## 도커로 설치하기

PostgreSQL을 쓰거나 도서관을 컨테이너 안에 두고 싶을 때 씁니다. 사서와 임베딩 검색은 위의 한 줄 설치에도 들어 있습니다. 준비물은 도커와 jq입니다(윈도우는 [WSL 2](https://docs.docker.com/desktop/features/wsl/)의 우분투).

```bash
git clone https://github.com/benedict-library/benedict.git
cd benedict
git checkout "$(git describe --tags --abbrev=0)"
bin/install-project --start example ~/projects/notes
~/projects/notes/.benedict/library room ping
```

- **받은 폴더는 지우지 않습니다:** 프로젝트가 이 폴더의 설정으로 도서관을 엽니다.
- **내 위키로 시작:** `--start example` 대신 `--wiki 위키_폴더`를 씁니다.
- **설치 끝:** `room ping`에 `"ready":true`와 버전이 나오면 끝입니다.
- **올린 뒤:** `room ping --shelf check`가 서가의 원본 수를 보여 줍니다. `"empty":true`면 서가가 붙어 있지 않습니다.
- **써 보기:** 그 폴더에서 에이전트 세션을 열고 "반품 기한이 며칠인지 근거와 함께 찾아 주고, 다음 세션이 이어서 할 수 있게 남겨 줘."라고 부탁합니다.
- **고른 값:** 마지막 요약에 보여 줍니다(`--memory`, `--database`, `--shelf`, `--autostart`, `--librarian`, `--semantic`). [임베딩 고르기](docs/embedding.ko.md) · [설치 안내](docs/docker-setup.md)
- **새 버전으로:** `git fetch --tags && git checkout "$(git describe --tags --abbrev=0 origin/main)"` 뒤 `bin/install-project ~/projects/notes`를 다시 실행합니다.

[설치 환경과 저장소](docs/portability.md) · [실별 명령](docs/agent-usage.md) · [검증 방법](docs/verification.md) · [보안](SECURITY.md) · [기여](CONTRIBUTING.md) · [MIT 라이선스](LICENSE)
