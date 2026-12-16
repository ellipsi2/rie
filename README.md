# rie-bot

말로 Claude Code, Codex, Antigravity에 일을 맡기는 Mac 앱.

## 만들기

Rust 1.99.1 (rustup)과 rune의 `rune` 명령이 필요하다. rune은 `Cargo.toml`에 적힌 rev로 고정한다.

```sh
cargo install --git https://github.com/anomalyco/rune --rev 7bd2e072f7b5c6da3d62fef0ad9a929fe72bba00 rune-cli
cd crates/app && rune bundle --format app --sign-identity - --out-dir ../../target/dist
ditto ../../target/dist/rie-bot.app /Applications/rie-bot.app
```

앱은 꼭 내장 디스크(`/Applications`)에서 켠다. 에이전트가 빌드로 바쁘게 만드는 디스크에서 켜면, macOS가 앱의 코드를 그 디스크에서 다시 읽는 동안 창이 멈춘다.

## 켜기

```sh
open /Applications/rie-bot.app                                             # 진짜 도구와 ElevenLabs를 쓴다
RIE_BOT_FAKE=1 /Applications/rie-bot.app/Contents/MacOS/rie-app             # 아무것도 부르지 않는 연습용
```

ElevenLabs 키는 로그인 키체인의 `rie-bot-elevenlabs` 항목(계정 `elevenlabs`)에서 읽는다.

마이크와 목소리, 그리고 품질·속도·비용이 걸린 값은 모두 앱의 설정(⌘,)에서 고른다. 그 목록과 처음 값은 `crates/core/src/tuning.rs`의 표 하나에 있다. 고른 값은 `~/Library/Application Support/rie-bot/state.json`에 남는다.

## 끝까지 이어 가기

에이전트의 턴이 끝나면 rie가 Claude Code를 한 번 불러, 부탁한 일이 정말 다 됐는지 본다. 남았거나 오류로 멈췄으면 까닭을 찾아 에이전트에게 다시 맡기고, 왜 멈췄는지와 무엇을 하게 했는지를 함께 말한다. 사용자만 정할 수 있는 것은 물어본다.

| 멈춘 까닭 | rie가 하는 일 |
|---|---|
| 남은 일, 오류, 자동 모드가 확인하지 못한 명령 | 기록을 보고 바로 이어서 하게 한다 |
| 사용량, 로그인, 서버, 없는 도구 | 한 번 알리고 10분마다 다시 해 본다 |
| 이어 갈 대화가 없어짐 | 부탁한 말을 모두 모아 새 대화로 이어 간다 |
| 앱이 꺼짐 | 앱을 다시 켜면 이어 간다 |
| 작업 폴더가 없거나 만들 수 없음 | 무엇이 문제인지 말하고 사용자를 기다린다 |
| 두뇌도 답하지 못함 | 1분, 5분, 15분 뒤에 이어서 하게 한다 |

세 번 이어서 해도 된 것이 하나도 없으면 멈추고 묻는다. 안전 확인을 끄거나 우회하게 하지 않으며, 허락은 여전히 사용자만 한다. 턴이 끝날 때마다 두뇌를 한 번 더 쓴다. 설정의 "멈춘 일 이어 가기"에서 횟수를 정하거나 끈다.

## 배우기

맡긴 일에 말을 더 보태야 했으면, 그 일이 끝날 때 Claude Code를 한 번 더 불러 다음에 처음부터 부탁할 것을 하나까지 찾는다. 찾은 것은 대화에 적고, 같은 프로젝트의 새 일을 맡길 때 쓴다. "그건 잊어 줘"라고 하면 지우고, 설정의 "고친 일에서 배우기"로 끈다. [Harness²](https://github.com/google-research/harness2)의 작업 사이 되풀이(harnessing-level recursion)에서 가져온 생각이며, 코드는 가져오지 않았다.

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
