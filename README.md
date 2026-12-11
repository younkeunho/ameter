<p align="center"><img src="assets/ameter.png" width="96" alt="ameter"></p>

# ameter

Windows 작업표시줄에 Codex, Claude, Higgsfield의 **남은 사용량**을 두 줄로 띄우는 작은 미터입니다.

<img src="docs/meter.png" width="225" alt="작업표시줄의 ameter">

```
CO  W  94% 5d22h   HF 7,747 11d20h
CC  W  82% 1d2h   F  68%   1d2h
```

| 이름 | 보여 주는 것 |
|---|---|
| `CO` | Codex 남은 사용량(5시간 `5h`, 주간 `W`)과 리셋까지 남은 시간 |
| `HF` | Higgsfield 남은 크레딧과 다음 월 충전까지 남은 시간 |
| `CC` | Claude 주간 전체(`W`)·페이블(`F`) 남은 사용량과 각 리셋까지 남은 시간 |

- 남은 양이 30%·15%·5% 아래로 내려가면 숫자가 노랑·주황·빨강으로 바뀝니다. 한동안 갱신되지 않은 값은 흐리게 표시합니다. Claude는 신선도 기준(서버 조회 10분, 상태줄만 사용하는 경우 30분)을 넘기면 퍼센트를 숨기고 `로그인해주세요` 등 조회 상태를 표시합니다.
- 아직 시작하지 않은 창은 `100%`로 표시하고 남은 시간을 비워 둡니다. 남은 시간이 없으면 시작 전입니다.
- Claude의 5시간 항목은 제거했습니다. 서버가 알려 주는 주간 전체와 페이블 한도만 구분하며, 없는 페이블 한도를 0% 사용으로 만들지 않습니다.
- 리셋 뒤로 아직 한 번도 읽지 못한 창은 0%나 100%로 꾸미지 않고 `—`로 표시합니다. `—`가 보이면 조회가 실패하고 있다는 뜻입니다.
- 오른쪽 클릭 메뉴에서 코덱스, 클로드의 **주간 (W)**·**페이블 (F)**, 힉스필드를 각각 켜고 끌 수 있습니다. Claude는 두 항목을 모두 끄면 조회도 멈춥니다. 더블클릭하면 바로 새로 고칩니다.
- 메뉴의 **미니 스타일**을 체크하면 코덱스, 클로드, 힉스필드 순으로 한 줄에 놓입니다. 이름 대신 각 서비스 색의 점을 쓰고, 남은 시간과 `W` 같은 라벨을 빼서 폭이 좁아집니다. 한 서비스에 한도가 둘 있을 때만 두 번째에 라벨을 붙여 구분합니다.
  ```
  ● 87%  ● 82%  F 68%  ● 7,113
  ```
  페이블만 켜 둔 경우에도 `F`는 남아서 주간 전체 수치와 구분됩니다.
- 미터는 작업 표시줄 안에 붙어 있어서 시작 메뉴를 열어도 가려지거나 깜빡이지 않습니다. 작업 표시줄과 함께 움직이므로, 전체 화면 앱(게임, 영상, 발표)이 작업 표시줄을 덮으면 같이 가려집니다.

## 어디서 읽나

전부 읽기 전용 조회입니다. 사용량이나 크레딧을 쓰는 호출은 하지 않고, 계정 이메일이나 조직 ID는 저장하지 않습니다.

| 항목 | 방법 | 주기 |
|---|---|---|
| Codex | 공식 `codex app-server`의 `account/rateLimits/read` | 1분 |
| Claude | Claude Code 로그인으로 Anthropic 서버의 사용량 조회(그게 안 될 때는 로그인된 Aside 브라우저로 claude.ai 사용량 조회) 및 Claude Code 상태줄의 `rate_limits.limits`에서 `weekly_all`과 페이블 `weekly_scoped` 분리 | 2분, 상태줄이 갱신될 때 |
| Higgsfield | `higgsfield account status` / `account transactions` | 1분 (충전일은 6시간마다) |

- Claude는 먼저 Claude Code가 저장해 둔 로그인(`%USERPROFILE%\.claude\.credentials.json`)으로 `api.anthropic.com/api/oauth/usage`에 GET 요청 하나를 보냅니다. 브라우저는 필요 없습니다.
- 이 로그인의 토큰은 8시간쯤이면 만료됩니다. 만료되면 ameter가 Claude Code와 같은 방식으로 갱신해 같은 파일에 저장하므로, Claude Code(터미널)를 켜지 않아도 계속 읽습니다. Claude Code가 쓰는 갱신 잠금(`.oauth_refresh.lock`)과 쓰기 잠금(`.storage-write.lock`)을 같이 지키고, 갱신 중 파일이 바뀌었으면 덮어쓰지 않습니다. 로그인 항목 말고 다른 내용은 그대로 둡니다.
- 로그인 자체가 끝나면(갱신 토큰 만료, 로그아웃) 미터는 `로그인해주세요`로 표시합니다. 터미널에서 `claude`를 실행해 `/login` 하면 됩니다. Claude 데스크톱 앱 로그인은 이 파일과 따로 관리되므로 대신할 수 없습니다.
- Aside 조회는 Claude Code 로그인으로 읽지 못할 때만 합니다. Aside 브라우저 안에서 탭 줄에 나오지 않는 숨은 탭을 하나 열어 두고, 그 탭에서 사용량 GET 요청 두 개를 보냅니다. 방문 기록에는 남지 않습니다.
- Aside에서 원격 디버깅을 켜 두어야 합니다(주소창에 `chrome://inspect/#remote-debugging`). ameter가 연결하면 Aside가 "원격 디버깅을 허용하시겠습니까?"라고 묻습니다. 그 창에서 **허용**을 누르면, 연결이 유지되는 동안 다시 묻지 않습니다. Aside나 ameter를 다시 켜면 한 번 더 묻습니다.
- 로그인이나 브라우저 연결 승인이 필요한 동안 미터는 `로그인해주세요`로 표시합니다. 연결 승인 창에서 **취소**를 누르면 Aside를 다시 켤 때까지 다시 묻지 않습니다.
- Aside 브라우저가 꺼져 있으면 Aside 조회를 건너뜁니다. 브라우저를 대신 띄우지 않습니다.
- Higgsfield는 다음 충전일을 따로 알려 주지 않습니다. 그래서 가장 최근 구독 크레딧 지급일에 한 달을 더해 계산합니다.

## 설치

1. [Releases](https://github.com/younkeunho/ameter/releases)에서 `ameter.exe`와 `ameter-cli.exe`를 받아 같은 폴더에 둡니다(예: `%LOCALAPPDATA%\Programs\ameter`).
2. `ameter.exe`를 실행합니다.
3. Windows에 로그인할 때 자동으로 켜지게 하려면:
   ```
   ameter-cli autostart on
   ```
4. Claude Code 상태줄과 연결하려면(선택):
   ```
   ameter-cli install-claude
   ```
   원래 쓰던 상태줄은 ameter 뒤에서 그대로 실행되므로 출력도 그대로입니다. 바꾸기 전 설정은 백업해 두고, `ameter-cli uninstall-claude`로 원래대로 되돌립니다.

쓰는 서비스의 CLI만 있으면 됩니다. Codex는 `npm i -g @openai/codex`를 설치한 뒤 `codex login`, Higgsfield는 `npm i -g @higgsfield/cli`를 설치한 뒤 로그인합니다. Claude는 Claude Code 로그인(`npm i -g @anthropic-ai/claude-code`를 설치한 뒤 터미널에서 `claude`를 실행해 `/login`)이 한 번 있으면 됩니다. Claude Code가 없으면 claude.ai에 로그인된 Aside 브라우저로 읽습니다.

## ameter-cli

| 명령 | 하는 일 |
|---|---|
| `install-claude [--passthrough "<명령>"]` | Claude Code 상태줄 연결. `--passthrough`로 뒤에서 실행할 상태줄을 직접 지정 |
| `uninstall-claude` | 연결 해제, 원래 상태줄 복원 |
| `autostart on` / `off` | Windows 시작 시 자동 실행 |
| `print` | 지금 값을 터미널에 출력 |
| `claude-statusline` | Claude Code가 부르는 상태줄 명령(직접 쓸 일은 없음) |

## 파일

`%LOCALAPPDATA%\ameter`에 값 캐시(`codex.json`, `claude.json`, `higgsfield.json`), 메뉴 설정(`display.json`), 로그, Claude 설정 백업(`backups\`)을 둡니다. 다음 환경 변수로 위치를 바꿀 수 있습니다: `AMETER_DATA_DIR`, `AMETER_CODEX_PATH`, `AMETER_HIGGSFIELD_PATH`, `AMETER_ASIDE_USER_DATA`(Aside의 `User Data` 폴더), `CLAUDE_CONFIG_DIR`(Claude Code와 같은 규칙의 설정 폴더).

## 빌드

```
cargo build --release
cargo test
```

`x86_64-pc-windows-gnu` 툴체인에서 빌드하고 테스트했습니다. 아이콘과 버전 정보는 `build.rs`가 직접 실행 파일에 넣으므로 rc.exe나 windres 같은 리소스 컴파일러는 필요 없습니다. 아이콘은 `python assets/icon.py`(Pillow)로 다시 그립니다.

## 라이선스

[MIT](LICENSE) © 2026 younkeunho
