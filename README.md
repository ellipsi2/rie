# rie-bot

말로 Claude Code, Codex, Antigravity에 일을 맡기는 Mac과 Windows 앱.

## 만들기

### Mac

Rust 1.99.1 (rustup)과 rune의 `rune` 명령이 필요하다. rune은 `Cargo.toml`에 적힌 rev로 고정한다.

```sh
cargo install --git https://github.com/anomalyco/rune --rev 7bd2e072f7b5c6da3d62fef0ad9a929fe72bba00 rune-cli
cd crates/app && rune bundle --format app --sign-identity - --out-dir ../../target/dist
ditto ../../target/dist/rie-bot.app /Applications/rie-bot.app
```

앱은 꼭 내장 디스크(`/Applications`)에서 켠다. 에이전트가 빌드로 바쁘게 만드는 디스크에서 켜면, macOS가 앱의 코드를 그 디스크에서 다시 읽는 동안 창이 멈춘다.

### Windows

Rust 1.99.1 (rustup)과 Git for Windows가 필요하다.

```powershell
cargo build --release -p rie-app      # target\release\rie-app.exe
```

`rie-app.exe` 하나로 돌아가니 원하는 폴더로 옮겨도 된다.

## 켜기

Mac:

```sh
open /Applications/rie-bot.app                                             # 진짜 도구와 ElevenLabs를 쓴다
RIE_BOT_FAKE=1 /Applications/rie-bot.app/Contents/MacOS/rie-app             # 아무것도 부르지 않는 연습용
```

Windows:

```powershell
.\target\release\rie-app.exe                              # 진짜 도구와 ElevenLabs를 쓴다
$env:RIE_BOT_FAKE=1; .\target\release\rie-app.exe         # 아무것도 부르지 않는 연습용
```

ElevenLabs 키는 로그인 키체인의 `rie-bot-elevenlabs` 항목(계정 `elevenlabs`)에서 읽는다. Windows에서는 자격 증명 관리자의 "일반 자격 증명" `rie-bot-elevenlabs`에서 읽는다. 명령으로 넣으려면:

```powershell
cmdkey /generic:rie-bot-elevenlabs /user:elevenlabs /pass    # 키는 물을 때 붙여 넣는다
```

마이크와 목소리, 그리고 품질·속도·비용이 걸린 값은 모두 앱의 설정(⌘, Windows에서는 Ctrl+,)에서 고른다. 그 목록과 처음 값은 `crates/core/src/tuning.rs`의 표 하나에 있다. 고른 값은 `~/Library/Application Support/rie-bot/state.json`, Windows에서는 `%LOCALAPPDATA%\rie-bot\state.json`에 남는다.

## 끝까지 이어 가기

큰 일은 rie가 단계로 나누어 계획을 세우고 알맞은 에이전트에게 맡긴다. 에이전트의 턴이 끝나거나 허락을 물으면 rie가 Claude Code를 한 번 불러 결과를 본다. 이때 프로젝트와 작업 폴더의 파일을 읽고 찾을 수만 있고, 고치거나 명령을 실행하지는 못한다. 남은 것이 있으면 다시 시키고, 다 됐으면 계획의 다음 단계를 맡긴다. 다른 에이전트가 이어받을 때는 앞 일의 작업 폴더에서 커밋과 커밋하지 않은 변경을 그대로 물려받는다.

에이전트가 물은 기술적인 것은 rie가 정해 답한다. 제품이 어때야 하는지처럼 사용자만 정할 수 있는 것은 물어본다. 위험한 일의 허락은 사용자만 하고, rie 혼자서는 거절만 할 수 있다.

일이 이어지는 동안 rie가 한 일은 대화에 글로만 남는다. 목표를 다 이뤘거나, 물어볼 것이 있거나, 멈춰야 할 때 소리 내어 말한다. 길이는 설정의 "대답 길이"를 따른다. 두뇌가 답하지 못하면 보고의 첫 문단을 읽고, 살펴보지 못했다고 밝힌다.

| 멈춘 까닭 | rie가 하는 일 |
|---|---|
| 남은 일, 오류, 자동 모드가 확인하지 못한 명령 | 기록과 파일을 보고 바로 이어서 하게 한다 |
| 사용량, 로그인, 서버, 없는 도구 | 다른 에이전트에게 넘기거나, 한 번 알리고 10분마다 다시 해 본다 |
| 이어 갈 대화가 없어짐 | 부탁한 말을 모두 모아 새 대화로 이어 간다 |
| 앱이 꺼짐 | 앱을 다시 켜면 이어 간다 |
| 작업 폴더가 없거나 만들 수 없음 | 무엇이 문제인지 말하고 사용자를 기다린다 |
| 두뇌도 답하지 못함 | 1분, 5분, 15분 뒤에 이어서 하게 한다 |

세 번 이어서 해도 된 것이 하나도 없으면 멈추고 묻는다. 안전 확인을 끄거나 우회하게 하지 않으며, 사용자가 멈춘 일은 다시 시키지 않는다. 턴이 끝나거나 허락을 물을 때마다 두뇌를 한 번 더 쓴다.

사용자가 말하지 않는 동안 rie가 스스로 할 수 있는 횟수는 설정의 "자율 진행 한도"로 정하며, 처음 값은 10번이다. 다 쓰면 어디까지 했는지 말하고 계속할지 묻는다. 사용자가 말하면 처음부터 다시 센다. 꺼도 브리핑은 하며, 남은 일을 이어서 시키지만 않는다.

## 배우기

맡긴 일에 사용자나 rie가 말을 더 보태야 했으면, 그 일이 끝날 때 Claude Code를 한 번 더 불러 다음에 처음부터 부탁할 것을 하나까지 찾는다. 찾은 것은 대화에 적고, 같은 프로젝트의 새 일을 맡길 때 쓴다. "그건 잊어 줘"라고 하면 지우고, 설정의 "고친 일에서 배우기"로 끈다. [Harness²](https://github.com/google-research/harness2)의 작업 사이 되풀이(harnessing-level recursion)에서 가져온 생각이며, 코드는 가져오지 않았다.

## 시험

```sh
cargo test --workspace     # 가짜 도구만 쓴다
ael check
```

창 없이 확인하는 `--snap`, `--tree`는 debug 빌드에만 있다. 배포용 빌드에 붙이면 진짜 앱이 켜진다.

## 구조

| 폴더 | 하는 일 |
|---|---|
| `crates/core` | 상태와 규칙. 바깥을 건드리지 않는다 |
| `crates/agents` | 일마다 세션과 작업 폴더 |
| `crates/voice` | 마이크, 스피커, ElevenLabs |
| `crates/brain` | 무엇을 할지 정하는 Claude Code 실행 |
| `crates/app` | 창, 그리고 위 부품을 잇는 `outside.rs` |

설계와 결정은 `.ael/`, 화면 목업은 `mockups/`에 있다.
