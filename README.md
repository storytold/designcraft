# 신문 지면 분석·편집 CLI

웹 작업은 같은 저장소의 [`frontend/`](frontend/README.md)와
[`backend/`](backend/README.md)로 나누어 관리합니다.
폴더 구조와 실행 방법은 [웹 모노레포 안내](WEB.md)에 정리되어 있습니다.

여러 호의 IDML을 분석하고 **같은 실제 면 번호끼리** 편집 가이드와 빈 IDML 템플릿을 만듭니다.
예를 들어 “23면을 만들어줘”라는 요청에는 23면의 가이드와 템플릿만 전달합니다.
각 호·문서·내부 페이지의 분석은 따로 보존합니다. 기본 결과를 신문 전체 Markdown 한 파일로 합치지 않습니다.

- `idml-render`: IDML 렌더링과 원본 서식·배치 분석.
- `scripts/build_editorial_library.py`: 호수별 원본 분석부터 면별 가이드·템플릿 생성까지 실행.
- `scripts/editorial_policy.py`: 사용자 전역 규칙·면별 예외와 편집 후 서식 검사.
- `scripts/build_page_guides.py`: 기존 분석 JSON을 재사용해 면별 규칙과 템플릿을 다시 생성.
- `designcraft-cli`: 문서 편집, 빈 템플릿 생성, IDML·PDF·PNG 출력과 MCP 서버.

사진의 기준 크기는 고정 규칙이 아닌 원본 사례로 보존합니다. 새 분석은 가로·세로 구분선과
표시된 부모 페이지의 선, 선에서 프레임 및 조판된 글자 경계까지의 간격을 따로 기록합니다.
기존 분석에 글리프 경계가 없으면 원본을 재분석해야 글자 여백을 측정할 수 있습니다.

CLI는 `cli/`, 공용 라이브러리는 `crates/`에 한 벌씩 있으며 루트 Cargo 설정·잠금 파일·빌드 폴더를 공유합니다.
Adobe InDesign 앱이나 GPU 없이 실행합니다. `.indd` 가져오기도 제공하지만 `.indd` 저장은 지원하지 않습니다.
자동 LLM 호출과 완성 지면의 품질을 평가하는 편집 하네스는 아직 구현하지 않았습니다.
`test/`의 로컬 기사·사진·결과는 앞으로 만들 하네스용으로 유지하며 이 추출기가 변경하지 않습니다.

## 실행 위치와 빌드

명령은 모두 저장소 루트에서 실행하는 **Windows CMD** 예시입니다. 경로는 루트 기준 상대 경로입니다.
Rust 1.95 이상과 Python 3.11 이상을 사용하며 Python 추가 패키지는 필요하지 않습니다.

```cmd
rustc --version
cargo --version
python --version
cargo build --release -p idml-render -p designcraft-cli
```

실행 파일은 `./target/release/idml-render.exe`, `./target/release/designcraft-cli.exe`입니다.
개발 중 빠른 빌드는 `cargo build -p idml-render -p designcraft-cli`를 사용합니다.
가이드 재생성기는 기본적으로 debug/release 중 가장 최근에 빌드한 편집 CLI를 선택합니다.

## 기존 분석으로 면별 규칙과 템플릿 만들기

이미 있는 분석을 다시 활용하려면 이 명령부터 실행합니다.

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\outputs\page-guides"
```

- 입력: 이전 `library.json`과 원본별 `analyses/*.json`.
- 처리: 실제 면 번호 대응 → 같은 면의 여러 호 비교 → 공통 속성·모든 변형 보존 → 빈 IDML 템플릿 생성·다시 열기·렌더링.
- 결과 찾기: `./outputs/page-guides/README.md`, 기계용 색인은 `./outputs/page-guides/latest.json`.
- 관찰·규칙 계산에는 원본 재분석이 필요 없습니다. **IDML 템플릿 생성에는 원본 IDML과 편집 CLI가 필요합니다.**
- 기존 분석 JSON과 과거 통합 Markdown은 변경하지 않습니다.

신문 전체에 적용할 규칙은 별도의 [전역 규칙 계층](docs/editorial-policy.md)에서 관리합니다.
사용자는 `corpus/editorial-rules.txt`에 “이미지의 비율을 유지한다”처럼 한 줄에 규칙 하나씩 적습니다.
Python CLI가 이 파일을 기본으로 읽고 편집 지침으로 전달합니다. 자연어 규칙은 에이전트가 실제 편집·시각 검토로 확인합니다.
전역 규칙은 사용자가 직접 추가하며 분석에서 후보·초안을 만들지 않습니다.
사용자가 승인한 전역 규칙에 면별 승인 예외를 속성별로 합성합니다. 입력 정책이 없으면 빈 상태를 유지합니다.
기존 전체 분석에도 `python -X utf8 scripts/editorial_policy.py build --library outputs/editorial-library --output outputs/editorial-policy`로
재분석 없이 추가할 수 있습니다. 새 빌더 실행에는 기본으로 포함되며 승인 정책은 `--editorial-policy`로 전달합니다.

캐시·중간 내보내기·검사 로그·실패한 실행은 저장소 루트 `tmp/`에 보관합니다.
완료된 분석 묶음만 출력 폴더로 옮기고, 최신 결과와 파일 내용이 같은 중복 실행은 `tmp/`에 남겨 둡니다.
시험 실행에는 `--output ".\tmp\작업명"`을 지정합니다. 광고 템플릿 작업본의 기본 위치는
`tmp/ad-templates/면번호/`이며 최종 기사 편집 결과만 `test/output/`에 둡니다.

23면만 생성하려면:

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\tmp\page-guides-23" --page 23
```

원본 IDML 없이 관찰·규칙·템플릿 설명만 만들려면:

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\tmp\page-rules-only" --no-idml-templates
```

편집 CLI를 직접 지정할 수도 있습니다.

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\outputs\page-guides" --template-cli ".\target\release\designcraft-cli.exe"
```

## 새 원본에서 전체 파이프라인 실행

한 실행에는 한 신문만 넣습니다. 첫 폴더는 호수, 파일·포장 폴더에는 실제 면 번호를 적습니다.

```text
corpus/newspapers/옥천신문/
  1230호/
    1면.idml
    22면,23면 폴더/
      22면,23면.idml
      Links/
      Document Fonts/
  1231호/
    1면.idml
    22면,23면 폴더/...
```

```cmd
python -X utf8 scripts\build_editorial_library.py --input ".\corpus\newspapers\옥천신문" --output ".\outputs\editorial-library" --newspaper "옥천신문"
```

매번 새 `run-...` 폴더를 만들고, 완료된 실행만 `latest.json`에 기록합니다.
새 실행의 `README.md`에서 면 번호를 선택하면 됩니다. 원본별 실패와 템플릿 생성 실패는 따로 기록합니다.
일부 작업이 실패하면 성공한 분석은 보존하고 종료 코드는 0이 아닙니다.

이미 분석한 JSON이 호수별 폴더에 있다면:

```cmd
python -X utf8 scripts\build_editorial_library.py --input ".\corpus\analysis-json" --output ".\outputs\editorial-library-from-json" --newspaper "옥천신문" --input-format json
```

JSON 입력만 있는 경우 IDML 템플릿은 `source_unavailable`로 표시하며 만들어진 척하지 않습니다.
가이드·규칙·원본별 관찰 파일은 사용할 수 있습니다.

대체 서체·렌더러·제한 시간을 지정하는 예:

```cmd
python -X utf8 scripts\build_editorial_library.py --input ".\corpus\newspapers\옥천신문" --output ".\outputs\editorial-library" --newspaper "옥천신문" --fallback-font "Malgun Gothic" --renderer ".\target\release\idml-render.exe" --template-cli ".\target\release\designcraft-cli.exe" --timeout 120
```

## 출력과 편집 에이전트 입력

기존 분석을 재사용하는 명령의 결과 구조입니다. 전체 파이프라인에서는 같은 묶음이 `run-.../page-guides/` 아래에 생깁니다.

```text
outputs/page-guides/
  README.md                       최신 면별 문서 링크
  latest.json                     완료된 실행과 면 번호별 경로
  run-.../
    index.json                    면 번호·원본·관찰·생성 상태 색인
    identity_review.json          번호 추정·충돌·보조 페이지 후보와 수정 형식
    global-rules.json             사용자 정책 스냅샷 (분석 기반 자동 추출 없음)
    global-guide.md               사용자 승인 규칙·적용 순서
    analyses/doc-....json          원본 분석 JSON 보관본
    structures/doc-....json        원본별 관계·연결·품질 관찰
    observations/doc-.../page-0003.json
    pages/0023/
      guide.md                    편집 에이전트가 먼저 읽을 23면 가이드
      rules.json                  공통 속성·모든 변형·빈도·각 근거
      effective-rules.json        승인된 전역 규칙과 해당 면 예외의 합성 결과
      examples.json               여러 호의 23면 사례 색인
      template.json               공통/변형 설명·기준 사례·실제 템플릿 ID 대응
      template.idml               새 원고용 빈 단일 지면 (생성 성공 시)
      template.png                다시 열고 렌더링한 미리보기
```

에이전트에는 **전역 규칙과 해당 면의 `effective-rules.json`, `guide.md`, `template.idml`, 새 기사·사진·캡션과 작업 지시**를 지정합니다.
`rules.json`, `template.json`, 해당 사례 분석은 필요한 부분만 추가로 읽게 합니다.
MCP는 이 가이드를 자동으로 읽지 않습니다. Codex가 자료를 읽고 판단하며 MCP는 조회·편집·출력을 수행합니다.

예시 지시:

> 23면 guide.md와 template.json을 읽고 template.idml을 열어 새 기사와 사진으로 편집해줘.
> 현재 문서의 프레임 ID를 다시 확인하고, 변형 후보를 무조건 공통 규칙으로 적용하지 마.
> 결과를 새 IDML·PDF·PNG로 저장하고 넘침·겹침을 확인해줘.

## 공통 규칙과 IDML 템플릿의 의미

- 파일 경로의 면 번호와 IDML 내부 페이지 순서를 구분합니다. `22면,23면.idml`의 세 번째 내부 페이지가 실제 23면일 수 있습니다.
- 페이지 수가 다르면 빈 요소/날짜 정보만 있는 보조 페이지 후보를 별도로 보존하고 나머지 페이지와 파일명 번호의 순서를 대응합니다. 추정 근거는 숨기지 않습니다.
- 상·하단 숫자 프레임이 번호와 일치하면 보강 근거로 기록합니다. 충돌·모호한 사례는 자동 집계에서 제외합니다.
- 같은 면 번호 안에서만 지면 크기·여백·단 설정, 스타일별 서체·크기·행간·자간, 반복 프레임 위치·잠금·감싸기 등을 비교합니다.
- 광고 후보/검토 결과와 지면 대비 점유율을 기록하며, 광고 위치·점유율이 다른 배치는 별도 조건으로 비교합니다.
  `--ad-map`으로 광고 프레임 전체 목록이나 광고 없음을 지정할 수 있습니다. 자세한 형식은 [광고 관찰](docs/editorial-library.md#광고-유무점유율과-배치-조건)을 참조하세요.
- 공통 속성은 필드별로 보존하고 변형도 전부 유지합니다. 호마다 다른 값을 평균 낸 배치를 만들지 않습니다.
- 동일 원본 내용과 내부 페이지의 복사본은 빈도에서 한 번만 셉니다. 같은 호의 여러 문서만으로 호수 간 공통성을 주장하지 않습니다.
- `common`은 독립 사례 전체, `recurring`은 80% 이상에서 관찰된 후보입니다. 최소 두 호가 필요하며 승인된 필수 규정이나 검증된 신뢰도가 아닙니다.
- 여러 페이지에 걸치거나 일부 프레임의 위치가 관찰되지 않은 story의 서식은 보존하되 해당 면 전용 규칙으로 집계하지 않습니다.
- 템플릿은 기준 사례의 원본 구조를 복사해 만듭니다. 각 호의 다른 배치 전체를 하나의 공통 배치라고 주장하지 않습니다.
- 본문·제목·캡션 등 새 원고 영역은 비우고 사진은 빈 프레임으로 바꿉니다. 공통 고정 문구 후보와 원본 부모 페이지 요소는 보존합니다.
- 빈 story는 첫 문단/문자 서식과 원본 스타일 정의를 유지합니다. 과거 기사의 강조 구간 전체가 빈 틀에 보존되는 것은 아닙니다.
- IDML을 다시 열어 프레임 위치를 확인하고 미리보기를 만듭니다. 분리·왕복 과정에서 프레임이 없어지거나 위치가 바뀌면 `blocked`로 남깁니다.
- 원본의 미지원 IDML 기능을 완전히 보존하거나 실제 InDesign과 동일하게 조판한다고 보증하지 않습니다.

번호 대응을 직접 수정할 때는 `identity_review.json`의 형식대로 원본 ID·SHA-256·내부 페이지·실제 면 번호를 지정합니다.

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\outputs\page-guides-reviewed" --page-map ".\corpus\page-map.json"
```

## 단일 IDML·폴더 분석과 PNG·PDF

```cmd
cargo run --release -p idml-render -- --in ".\corpus\input.idml" --analysis ".\outputs\single\analysis.json"
.\target\release\idml-render.exe --in ".\corpus\input.idml" --analysis ".\outputs\single\analysis.json"
cargo run --release -p idml-render -- --in-dir ".\corpus\idml" --analysis-dir ".\outputs\analyses"
cargo run --release -p idml-render -- --in ".\corpus\input.idml" --png-dir ".\outputs\preview" --scale 2
cargo run --release -p idml-render -- --in ".\corpus\input.idml" --pdf ".\outputs\single\layout.pdf"
cargo run --release -p idml-render -- --in ".\corpus\input.idml" --analysis ".\outputs\single\analysis.json" --png-dir ".\outputs\single\pages" --pdf ".\outputs\single\layout.pdf"
```

네이티브 폴더 분석은 바로 아래 IDML만 처리합니다. 호수별 하위 폴더 탐색에는 라이브러리 스크립트를 사용합니다.
입력 IDML과 연결 파일은 각각 최대 256MiB입니다. 사진은 IDML 옆이나 `Links`의 하위 폴더에서 찾고,
문서 폰트는 옆 `Document Fonts`에서 읽습니다. 심볼릭 링크를 해석한 뒤 패키지 밖의 파일은 읽지 않습니다.

설치 없이 여러 문서에서 공유할 폰트는 `test/fonts/` 같은 외부 폴더에 넣고 `--font-dir`로 지정합니다.
`.otf`, `.ttf`, `.ttc`, `.otc` 파일을 폴더 바로 아래에 놓습니다. 하위 폴더는 탐색하지 않습니다.
`test/`는 Git에서 제외되며 폰트 파일은 저장소에 추가하지 않습니다.

```cmd
.\target\debug\designcraft-cli.exe run --font-dir ".\test\fonts" --in ".\test\template.idml" --cmd font.list
.\target\debug\designcraft-cli.exe script edit.dcs --font-dir ".\test\fonts" --in ".\test\template.idml" --export edited.idml
.\target\debug\idml-render.exe --font-dir ".\test\fonts" --in edited.idml --analysis analysis.json --pdf edited.pdf
```

`build_editorial_library.py`와 `build_page_guides.py`도 같은 `--font-dir` 옵션을 지원합니다.
지정한 폴더는 문서를 열기 전에 읽으며 문서 옆 `Document Fonts`가 같은 서체/굵기보다 우선합니다.
없는 폴더·손상된 폰트·폴더 밖을 가리키는 폰트 링크는 오류로 보고합니다. 로컬 `run`/`script`에서 지원하며 `script --connect`에는 사용할 수 없습니다.

편집 프롬프트에는 다음 지시를 포함합니다:

> 모든 CLI 편집·분석·렌더링 명령에 `--font-dir "test/fonts"`를 지정한다. 시작 전에 원본의 `font.list`로
> `missing=false`, `styleMissing=false`를 확인한다. 누락 시 서체나 크기·행간을 임의로 바꾸지 말고 필요한
> 서체/굵기를 보고한다. 지면 가이드의 원본 서식을 유지하고 최종 결과에서도 대조한다.

원본 폰트가 없을 때 자동 한글 대체 순서는 Apple SD Gothic Neo, Malgun Gothic,
Noto Sans CJK KR, Noto Sans KR, Source Han Sans K입니다. 설치된 서체를 직접 지정할 수 있습니다.

```cmd
cargo run --release -p idml-render -- --in ".\corpus\input.idml" --png-dir ".\outputs\preview" --fallback-font "Malgun Gothic"
```

대체 폰트는 줄바꿈과 넘침을 바꿉니다. 원본 서식과 대체 후 측정치를 구분하며 기준 PDF의 결과로 단정하지 않습니다.
새 폰트 파일은 저장소에 추가하지 않습니다. 선택적 빌드 폰트는 `storytold/craft-fonts`의 외부 입력입니다.

## CLI·MCP로 편집

```cmd
cargo run -p designcraft-cli -- --help
cargo run -p designcraft-cli -- commands
cargo run -p designcraft-cli -- describe story.setText
cargo run -p designcraft-cli -- describe file.exportTemplate
```

UTF-8 스크립트 `./outputs/edit.dcs`의 예:

```text
document.inspect
story.setText {"story":"$0.stories.0.id","text":"교체할 기사 본문"}
```

실제 작업에서는 inspect 결과로 대상 story를 먼저 확인합니다.

```cmd
cargo run -p designcraft-cli -- script ".\outputs\edit.dcs" --in ".\corpus\input.idml" --export ".\outputs\edited.idml" --export ".\outputs\edited.pdf" --export ".\outputs\edited.png"
cargo run -p designcraft-cli -- mcp --automation-read-root ".\corpus" --automation-read-root ".\outputs" --automation-write-root ".\outputs"
```

`--save`는 DesignCraft 고유 형식 저장용이고 IDML은 `--export`를 사용합니다.
`render_page`는 0부터 세는 내부 페이지 번호, `file.exportPdf`의 pages는 1부터 세는 내부 위치를 받습니다.
둘 다 신문의 실제 면 번호와 구분합니다. 분석 프레임 좌표는 페이지 로컬이고 편집 명령은 spread 좌표입니다.
옛 보고서에 페이지 원점 정보가 없으면 `document.inspect`로 현재 페이지 원점을 확인해야 합니다.

## 이전 통합 Markdown 방식

기존 `editing_context.md`는 과거 결과로 보존합니다. 새 기본 전달물은 면별 가이드·IDML 템플릿입니다.
이전 전체 집계와 통합 문서도 필요할 때만 `--legacy-context`를 명시합니다.

```cmd
python -X utf8 scripts\build_editorial_library.py --input ".\corpus\newspapers\옥천신문" --output ".\outputs\editorial-library-legacy" --newspaper "옥천신문" --legacy-context --top-k 3
python -X utf8 scripts\build_editing_context.py --library ".\outputs\editorial-library-legacy"
python -X utf8 scripts\build_editing_context.py --library ".\outputs\editorial-library-legacy" --page-id "PAGE_ID" --output ".\outputs\editing_context_target.md"
python -X utf8 scripts\build_editing_context.py --library ".\outputs\editorial-library-legacy" --output ".\outputs\editing_context_large.md" --max-kib 1024
```

`PAGE_ID`는 이전 library.json의 실제 식별자로 바꿉니다. 새 “23면” 선택에는 `build_page_guides.py --page 23`을 사용합니다.

## 제한·검사·문서

입력은 최대 1,000파일, 전체 1,000페이지·50,000요소·50,000서식 레코드입니다.
원본 JSON은 최대 32MiB, 개별 면 가이드는 128KiB입니다. 초과 시 조용히 자르지 않고 실패합니다.
프레임 대응 비교는 면 번호 그룹당 200,000회로 제한하고 잘린 경우 명시합니다.
기사·사진·캡션 관계와 크롭 의도는 여전히 후보입니다. 상세한 동작·제한은 [면별 라이브러리](docs/editorial-library.md)를 참고하세요.
`corpus/`, `outputs/`, `test/`, `tmp/`는 Git에서 제외합니다. 원본 신문·사진·문서 폰트를 커밋하지 않습니다.

```cmd
python -X utf8 -X pycache_prefix=tmp/pycache -m unittest discover -s scripts/tests -v
cargo test -p idml-render
cargo xtask ci
rustup target add wasm32-unknown-unknown
python -X utf8 scripts\build_page_guides.py --help
python -X utf8 scripts\build_editorial_library.py --help
.\target\release\idml-render.exe --help
```

WASM 타깃이 없으면 먼저 설치합니다. `cargo xtask ci`는 포맷·PDF 의존성·Clippy·전체 Rust 테스트·에셋 출처·계층·WASM을 검사합니다.
Python 테스트는 별도로 실행합니다. 실제 신문 결과와 편집 에이전트 품질 평가는 아직 별도 검증이 필요합니다.

- [분석 JSON 스키마](docs/editorial-analysis.md)
- [면별 가이드와 템플릿](docs/editorial-library.md)
- [웹 편집 화면과 API](WEB.md) · [Docker + Caddy 실행](deploy/README.md)
- [알려진 한계](docs/gaps.md) · [진행 상황](ROADMAP.md)
- [에셋 출처](ASSETS.md) · [법적 고지](NOTICE) · [MIT](LICENSE-MIT) / [Apache-2.0](LICENSE-APACHE)

폰트·이미지·프로필·브랜드 자료의 별도 조건과 원본 자료의 권리를 존중하고 법적 고지를 유지합니다.
