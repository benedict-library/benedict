# 베네딕트 도서관 · Benedict

**에이전트와 페르소나를 위한 나의 도서관을 만듭니다.**

[English](README.md) · [도서관 운영 방법](docs/method.ko.md) · [에이전트 사용법](docs/agent-usage.md) · [변경 기록](CHANGELOG.md)

## 한 줄로 설치하기

도커·파이썬·관리자 권한 없이 설치합니다. 설치기는 내려받은 파일을 릴리스의 SHA256SUMS로 확인합니다.

**윈도우** (PowerShell, WSL 없이)

```powershell
irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex
```

**리눅스 · 맥**

```bash
curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh
```

**그다음** 새 터미널에서:

```bash
benedict room serve        # 방을 켭니다(이 창은 열어 둡니다)
benedict search 낱말       # 다른 창에서 찾기
benedict read 페이지.md    # 원문 읽기
```

- **예제 도서관으로 시작:** 리눅스·맥은 줄 끝을 `sh -s -- --start example`로, 윈도우는 먼저 `$env:BENEDICT_START='example'`을 실행합니다.
- **로그인 때 자동 시작:** `--autostart`를 붙이거나 `BENEDICT_AUTOSTART=1`을 둡니다.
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

사서 일정·의미 검색·PostgreSQL이 필요할 때 씁니다. 준비물은 도커와 jq입니다(윈도우는 [WSL 2](https://docs.docker.com/desktop/features/wsl/)의 우분투).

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
- **써 보기:** 그 폴더에서 에이전트 세션을 열고 "반품 기한이 며칠인지 근거와 함께 찾아 주고, 다음 세션이 이어서 할 수 있게 남겨 줘."라고 부탁합니다.
- **고른 값:** 마지막 요약에 보여 줍니다(`--memory`, `--database`, `--shelf`, `--autostart`, `--librarian`, `--semantic`). [임베딩 고르기](docs/embedding.ko.md) · [설치 안내](docs/docker-setup.md)
- **새 버전으로:** `git fetch --tags && git checkout "$(git describe --tags --abbrev=0 origin/main)"` 뒤 `bin/install-project ~/projects/notes`를 다시 실행합니다.
- **에이전트에게 맡기기:** "이 프로젝트에 베네딕트를 설치해 줘"라고 하면 [install.md](install.md)를 따릅니다.

[설치 환경과 저장소](docs/portability.md) · [실별 명령](docs/agent-usage.md) · [검증 방법](docs/verification.md) · [보안](SECURITY.md) · [기여](CONTRIBUTING.md) · [MIT 라이선스](LICENSE)
