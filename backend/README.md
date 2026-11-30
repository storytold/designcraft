# DesignCraft Editorial API

신문 자료 분석부터 원고·사진 관리, 배치 계획, 실제 IDML 편집, PDF 검수와
최종본 다운로드까지 연결하는 FastAPI 백엔드입니다.
Docker·Caddy 구성은 [배포 안내](../deploy/README.md)에 있습니다.
실제 연결된 웹 화면은 같은 저장소의 [`../frontend/`](../frontend/README.md)에 있으며,
전체 구조는 [웹 모노레포 안내](../WEB.md)에 정리되어 있습니다.
기존 `feat/fastapi-render-wrapper`의 렌더 작업 API를 가져와 확장했습니다.

모델/API 키는 필요하지 않습니다. 기본 편집 작업은 `awaiting_plan`에서 대기합니다.
모델 어댑터를 주입하거나 구조화된 배치 계획을 제출하면 실제 네이티브 편집을 실행합니다.
모델이 없는 상태를 편집 성공으로 처리하지 않습니다.

## 실행

저장소 루트에서 Python 3.11 이상, `uv`, `pdftoppm`이 필요합니다.
원본 Rust 라이브러리에는 Python/HTTP 의존성을 추가하지 않았습니다.

```powershell
cargo build -p designcraft-cli -p idml-render
$env:UV_PROJECT_ENVIRONMENT = "$PWD/tmp/venvs/editorial-api"
$env:UV_CACHE_DIR = "$PWD/tmp/uv-cache"
uv sync --project backend --locked

$env:DESIGNCRAFT_CLI_BIN = "$PWD/target/debug/designcraft-cli.exe"
$env:IDML_RENDER_BIN = "$PWD/target/debug/idml-render.exe"
$env:IDML_API_TOKEN = '<choose-a-local-token>'
$env:IDML_API_CORS_ORIGINS = 'http://localhost:5173'
# 선택: 외부 폰트 디렉터리. 폰트 파일을 Git에 추가하지 않습니다.
# $env:IDML_FONT_DIR = "$PWD/test/fonts"
uv run --project backend --locked python -m render_api
```

기본 주소는 `http://127.0.0.1:8000`입니다. `/docs`와 `/openapi.json`에서 계약을 확인합니다.
네이티브 실행 파일은 서버 시작 시 실제 존재해야 합니다. 다른 경로의 빌드를 사용하면 두 환경 변수를 지정합니다.
Linux/macOS에서는 실행 파일의 `.exe`를 제외합니다.
서버 설정의 상대 경로는 현재 실행 폴더 대신 저장소 루트를 기준으로 해석합니다.

| 환경 변수 | 기본값 / 의미 |
| --- | --- |
| `IDML_RENDER_BIN` | PATH의 idml-render 또는 target/release/idml-render |
| `DESIGNCRAFT_CLI_BIN` | target/release/designcraft-cli |
| `PDFTOPPM_BIN` | pdftoppm |
| `IDML_API_DATA_DIR` | tmp/editorial-api: SQLite, 업로드, 분석, 시도별 중간 결과 |
| `IDML_API_FINAL_DIR` | test/output/web-editorial: 채택한 최종 ZIP |
| `IDML_EDITORIAL_POLICY` | corpus/editorial-rules.txt: 프로젝트 정책이 없을 때 읽는 사용자 원문 |
| `IDML_FONT_DIR` | 외부 폰트 디렉터리; 생략 가능 |
| `IDML_API_TOKEN` | 설정하면 /api 및 /renders 전체에 Bearer 인증 |
| `IDML_API_TOKEN_FILE` | 토큰 파일 경로. 4096 bytes 이하의 한 줄 ASCII 토큰, TOKEN과 동시 지정 불가. 읽기 실패·빈 파일은 시작 오류 |
| `IDML_API_CORS_ORIGINS` | 쉼표로 구분한 정확한 프론트엔드 origin; 기본 허용 없음 |
| `IDML_API_RENDER_WORKERS` | 렌더 큐와 편집 큐 각각 1개 작업자, 최대 8 |
| `IDML_API_MAX_JOBS` | 각 큐의 작업 한도 16 |
| `IDML_API_RENDER_TIMEOUT` | 네이티브 명령당 300초, 최대 3600초 |
| `IDML_API_MAX_UPLOAD_BYTES` | 파일당 2147483648 bytes (2 GiB) |
| `IDML_API_MAX_UNPACKED_BYTES` | 패키지 압축 해제 총 8589934592 bytes (8 GiB) |
| `IDML_API_MAX_UNPACKED_FILE_BYTES` | 압축 해제 파일당 2147483648 bytes (2 GiB) |
| `IDML_API_UPLOAD_TIMEOUT` | 업로드 전송 제한 900초, 최대 3600초 |

큰 IDML 패키지는 위 환경 변수로 한도를 조정한 뒤 서버를 재시작합니다. 크기 값은 양의 정수
바이트 단위입니다. 요청 본문은 파일 한도에 multipart 여유 1 MiB를 더해 제한하며,
파일을 메모리에 통째로 올리지 않고 디스크로 처리합니다. 압축 해제 항목 수는 최대 512개이고
외부 패키지의 ZIP64는 지원하지 않습니다. 네이티브 IDML 파서와 렌더링 한도는 별도입니다.

서버 프로세스와 Uvicorn worker는 **하나**만 실행합니다. 같은 저장소를 쓰는 중복 프로세스는
인스턴스 잠금으로 거부합니다. SQLite는 재시작 후에도 자료와 기록을 유지합니다.
`IDML_API_DATA_DIR`에는 원본 업로드도 있으므로 서버 사용 중 임의로 지우지 않습니다.

## 프론트엔드 연결 순서

모든 JSON 변경 요청은 알 수 없는 필드를 거부합니다. UUID는 문자열로 전달합니다.
조회 응답은 `id`, `project_id`, `kind`, `version`, `created_at`, `updated_at`, `data`로 구성됩니다.
수정할 때 조회한 `version`을 `expected_version`으로 전달합니다. 충돌하면 409를 받고 다시 조회합니다.
목록은 `items`, `total`, `limit`, `offset`을 반환합니다.

1. `GET /api/capabilities`에서 모델·CLI·PDF 미리보기 사용 가능 여부를 조회합니다.
2. `POST /api/projects`로 신문 프로젝트를 만듭니다.
3. `POST /api/projects/{id}/assets`에 multipart `type`, `file`을 전송합니다.
   `source`와 `template`은 IDML 또는 안전하게 제한된 패키지 ZIP, `photo`는 PNG/JPEG,
   `reference`는 PDF, `font`는 TTF/OTF 또는 폰트 ZIP입니다. 패키지 ZIP은 루트나 상위 포장 폴더
   안의 IDML 한 개와 같은 위치의 `Links/`, `Document Fonts/`, INDD/PDF/TXT/IDLK 동반 파일을
   허용합니다. INDD만 있거나 IDML이 여러 개면 명시적으로 거부합니다.
   등록한 폰트는 프로젝트 공통 자료로 새 분석·추출·편집 작업에 스냅샷됩니다. 편집 요청에서
   `font_asset_ids`를 생략/null로 보내면 공통 폰트, 명시적 목록(빈 목록 포함)은 그 목록을 사용합니다.
4. `POST /api/projects/{id}/analyses`로 `sources: [{asset_id, issue}]`를 접수합니다.
   `GET /api/analyses/{id}`를 폴링하고 완료된 파일의 `download_url`을 사용합니다.
   소스별 네이티브 수치와 기사 그래프가 제공됩니다. story/thread 직접 근거와 공간적 추정,
   클리핑 측정 여부, 부분 구분선, 면 정보 출처를 기존 엔진의 표현대로 보존합니다.
5. 기존 한 면에서 빈 편집 템플릿을 얻으려면
   `POST /api/projects/{id}/templates/extract`에
   `{source_asset_id, page_index, printed_page}`를 보냅니다.
   완료 후 `POST /api/projects/{id}/assets/from-analysis`에
   `{analysis_id, filename: "template.idml"}`을 보내 편집 자산으로 등록합니다.
   `template-bindings.json`은 원본과 템플릿의 대응을 설명합니다.
6. `POST /api/projects/{id}/templates`에 빈 템플릿 `asset_id`와 이름을 등록합니다.
   `guide`, `observations`, `analysis_id`로 과거 관찰을 연결할 수 있습니다.
   자동으로 신문 전체 규칙이나 새 템플릿 종류를 늘리지 않습니다.
7. `POST /api/projects/{id}/article-packages`에 multipart `file`로 기사·사진 ZIP을 보냅니다.
   TXT(UTF-8/UTF-16 BOM/CP949), DOCX, HWP 5.x, HWPX 원고와 PNG/JPEG 사진을 읽고 한 트랜잭션으로
   등록합니다. 기사별 폴더 및 같은 파일명/파일명_01 사진을 연결하고, 모호한 사진은 연결하지 않고
   경고로 보고합니다. 응답은 `package`, `articles`(ID·제목·원본 경로·사진 수), `photo_count`,
   `warnings`입니다. 원본 ZIP도 내려받을 수 있습니다. 파일 하나라도 손상되면 등록 전체를 취소합니다.
   최대 64개 원고, 원고 파일 16 MiB, 기사 200,000자, ZIP 본문 합계 2,000,000자입니다.
   60초 제한 자식 프로세스에서 압축·XML·HWP를 읽고, 서식·표 구조·수식·내장 그림은 재현하지 않습니다.
   암호·배포용·DRM HWP와 HWP 3.x는 거부합니다. 제목은 파일명으로 시작하므로 원고를 검토해야 합니다.
   개별 등록은 기존 `POST /api/projects/{id}/articles`를 사용합니다.
   제목, 부제, 본문, 기자명, 중요도, 기사별 `photos: [{asset_id, caption}]`, 지시를 받습니다.
8. `GET/PUT /api/projects/{id}/policy`로 사용자 정책을 확인하거나 명시적으로 저장합니다.
   `text`는 한 줄 한 규칙입니다. 빈 줄과 `#` 주석은 제외하고 원문과 해시도 보존합니다.
   `page_exceptions`는 실제 면 번호 문자열에 대응하는 **사용자 작성** 예외 목록입니다.
   프로젝트 정책이 없으면 설정된 사용자 정책 파일을 새로 읽습니다. 파일이나 승인된 예외를
   분석 결과로 고치지 않습니다. 정책 이력은 resources의 `kind=policy-revision`으로 조회합니다.
9. `POST /api/projects/{id}/edit-jobs`로 원고, 템플릿, 호수·면 번호·면명·발행일과
   광고·사진 체크리스트를 고정합니다. 이후 자료를 수정해도 해당 작업 스냅샷은 바뀌지 않습니다.
10. `GET /api/edit-jobs/{id}/context`는 고정된 자료와 Plan JSON Schema를 반환합니다.
    모델 미연결이면 `POST /api/edit-jobs/{id}/plan`에 배치 계획을 직접 제출합니다.
    어댑터가 연결되면 `/request-plan`을 호출합니다. 모델 미연결은 503 `model_not_configured`입니다.
11. 작업을 폴링하며 attempt의 PDF와 PDF에서 생성한 PNG를 검토합니다.
    `/resources/{id}/events?after={sequence}`는 커서 기반 변경 이력입니다.
12. 검수 내용을 `PUT /api/edit-jobs/{id}/attempts/{n}/review`로 기록합니다.
    수정하려면 `POST /api/edit-jobs/{id}/revisions`에 `base_attempt`와 요청을 보낸 뒤
    새 전체 배치 계획을 제출합니다. 이전에 렌더된 IDML을 입력으로 사용합니다.
    `base_attempt: null`이면 최초 템플릿에서 다시 시작합니다. 실패도 포함하여 최대 5회입니다.
13. `POST /api/edit-jobs/{id}/accept`로 검토한 시도를 명시적으로 선택합니다.
    마지막 시도가 실패해도 앞서 성공한 시도를 선택할 수 있습니다.
    `/api/edit-jobs/{id}/final`에서 IDML/PDF/PDF 기반 PNG, 검수·정책 스냅샷 ZIP을 받습니다.
    `manifest.json`에 선택한 시도·전체 시도·채택 이유를, `검수결과.md`에 수동 검수의 남은 항목을 기록합니다.

## 광고와 사진

템플릿의 `ad_slots`는 이름별 spread 좌표 `{x,y,width,height}`입니다. 광고가 두 개라는 가정은 없습니다.
`ad_slot_names`에는 슬롯별로 원본 광고 객체의 **명시적으로 확인한 이름**을 등록할 수 있습니다.
`replaceable_names`에는 교체를 허용한 원본 프레임 이름만 등록합니다.
원본 IDML의 이름은 엔진의 document.inspect 결과로 확인합니다.

편집 작업의 `ads`는 모든 알려진 슬롯에 각각 true/false를 전달해야 합니다.
`ads_reviewed: true`는 광고가 없는 경우에도 필요합니다. true인 공간을 침범하는 기사 배치를 거부합니다.
false인 광고의 등록된 객체 이름은 편집에서 제거합니다. 객체가 확인되지 않았거나 부모 페이지에
있는 광고는 자동 제거를 보장하지 않으므로 템플릿/PDF를 검토해야 합니다.

기사마다 `photos` 체크리스트 항목 하나가 필요합니다. 예:

```json
{"article_id":"ARTICLE_UUID","decision":"omit","asset_ids":[],"reason":"사진 없이 읽는 짧은 기사"}
```

`use`에는 해당 기사에 연결된 사진 ID가 필요합니다. 선택하지 않은 사진을 계획에 넣거나,
선택한 사진·캡션을 누락하면 422입니다. 사진 배치는 비율을 유지하는 채움/맞춤 두 방식만 받습니다.
크롭의 피사체 보존 여부는 PDF 검수에서 확인합니다.

## 배치 계획과 검수

Plan은 임의 DCS, 셸 명령, 로컬 경로를 받지 않습니다. `text`의 각 항목은 기사 ID와
`title|subtitle|body|reporter|caption` 필드를 참조합니다. 실제 텍스트는 서버가 스냅샷에서 가져옵니다.
본문이 여러 프레임에 걸치면 `frames`에 **읽기 순서대로** 사각형을 나열하면 하나의 story로 연결합니다.
비어 있지 않은 기사 필드는 각각 정확히 한 번 배치해야 합니다. 내보낸 IDML을 다시 열어 원문을 대조합니다.

`style`은 글자 크기, 행간, 선택적 `font_family`를 받습니다. `identity`는 호수·실제 면 번호·면명·발행일을
독립적으로 배치합니다. `separators`는 방향과 가는 사각형을 받습니다.
모든 좌표는 **spread 공간의 pt**입니다. `page_index`는 0부터 시작하며 실제 면 번호와 다릅니다.
템플릿 스타일과 고정 요소는 유지하고, 이번 작업이 만든 이름표가 있는 요소만 다음 시도에서 교체합니다.
프레임 이름을 확인하지 않고 기존 원고나 머리말을 지우지 않습니다.

각 attempt에는 IDML/PDF/PNG, 분석 JSON, preflight, 명령·종료 코드·경고 로그와 QA가 남습니다.
실패한 경우 생성된 부분 결과도 보존합니다. 다운로드 URL은 attempt 번호에 고정됩니다.
`qa.source_text_preserved`, `overset_stories`, preflight 등은 기술 결과입니다.
`editorial_quality: requires_review`와 `pdf_visually_reviewed: false`는 자동 검사로 바꾸지 않습니다.

검수 기록의 `items`에는 QA의 `required_review_keys`와 `policy`의 모든 key가 필요합니다.
각각 `verdict: pass|issue|unmeasured`, 구체적인 `evidence`를 기록합니다. 자연어 사용자 규칙,
기사 흐름, 빈 영역, 사진·캡션, 구분선, 폰트, 면 정보는 별도 검토합니다.
PDF를 실제로 확인한 뒤에만 `pdf_visually_reviewed: true`로 기록합니다.
미해결·미측정 항목, 넘침, 폰트 누락, preflight 경고·오류가 있으면 채택 시
`acknowledge_remaining_issues`와 이유가 필요합니다.
API는 사용자가 입력한 검수 진술을 기록하며 실제 관찰 여부를 독립적으로 인증하지 않습니다.

취소는 `POST /api/resources/{id}/cancel`입니다. 대기 작업은 즉시 취소하고 실행 중인 네이티브
프로세스는 종료합니다. 재시작 때 queued 작업은 이어서 실행하고 중단된 running 작업은 실패 기록으로 남깁니다.
일반 자료는 `DELETE /api/resources/{id}`로 지울 수 있지만 참조 중인 자료, 정책 이력과 작업 증거는 보존합니다.

## 모델 어댑터

`render_api.planner.Planner`는 `name`과 `plan(context)`를 가진 인터페이스입니다.
프로바이더별 SDK나 키 형식을 지정하지 않았습니다.

```python
from render_api.app import create_app
from render_api.editorial_models import Plan


class MyPlanner:
    name = "my-provider"

    def plan(self, context):
        # Provider call with a bounded timeout; use context['plan_schema'].
        # Return the provider response only after validating it.
        return Plan.model_validate(provider_result)


app = create_app(planner=MyPlanner())
```

어댑터는 사용자 정책을 만들거나 수정하지 않습니다. 환경 변수에 키를 넣는 것만으로
모델이 자동 연결되지는 않습니다. 키는 어댑터가 서버에서 읽고 브라우저나 로그에 반환하지 않습니다.
추가 질문이 필요하면 `ClarificationRequest`를 반환합니다. 외부 모델 실행기는 `/questions`를 호출할 수도 있습니다.
`awaiting_input` 상태에서는 `/answers`로 모든 질문에 답해야 `awaiting_plan`으로 돌아옵니다.
질문과 답변은 현재 작업의 기록으로 남고 전역 정책으로 승격되지 않습니다.
어댑터의 네트워크 시간 제한·재시도는 구현체가 책임집니다. 모델 응답 중 사용자가 작업을
수정하거나 취소하면 오래된 버전의 응답은 409로 거부됩니다.

## 범위와 한계

단일 사용자/공유 Bearer 인증의 로컬 서비스입니다. 사용자 계정·조직 격리·배포·외부 모델 연결은 포함하지 않습니다.
인증을 구성해도 네이티브 실행은 OS 샌드박스가 아닙니다. 업로드 IDML의 링크는 서버 파일 경로를
참조할 수 있으므로 공개 인터넷용 다중 사용자 서비스로 노출하려면 별도 프로세스/파일 접근 격리가 필요합니다.
본문 필드와 사진은 개별 입력이나 ZIP으로 등록합니다. ZIP은 TXT·DOCX·HWP 5.x·HWPX 본문을
일반 텍스트로 읽습니다. PDF OCR과 의미 기반 자동 기사 분리는 제공하지 않습니다.
참고 PDF는 원본 자산으로 보관·조회하며 PDF 객체 순서를 기사 읽기 순서로 사용하지 않습니다.
분석은 소스별 엔진 관찰과 관계 그래프입니다. 호수 간 군집화·가이드 통합은 기존 scripts 빌더의 영역이며
이 API가 분석 관찰을 자동으로 전역 규칙이나 새 템플릿으로 등록하지 않습니다.
부모 페이지의 재정의, 복잡한 클리핑, 이름 없는 광고, 외부 링크 및 폰트 가용성은 기존 엔진의 한계를 따릅니다.
선택한 신규 사진은 IDML에 임베드됩니다. 원본 템플릿의 외부 연결 자산은 최종 ZIP에 자동 수집하지 않으므로
독립 배포 전 연결 누락을 검토해야 합니다. 프로젝트 공통 폰트는 작업 생성 시 고정되고,
서버 외부 폰트 폴더와 함께 작업용 폰트 폴더에 준비됩니다.

## 검증과 명세 생성

```powershell
uv run --project backend --locked ruff check backend
uv run --project backend --locked ruff format --check backend
uv run --project backend --locked python -X pycache_prefix=tmp/pycache -m pytest backend/tests -q -o cache_dir=$PWD/tmp/pytest-cache/editorial-api
uv run --project backend --locked python -X pycache_prefix=tmp/pycache -m render_api.export_openapi
```

테스트 입력은 합성 IDML·그림입니다. 실제 기사·신문·폰트를 Git에 넣지 않습니다.
네이티브 테스트는 두 실행 파일과 pdftoppm이 있을 때 실제 편집·렌더링을 수행합니다.
명시적 환경 변수 `DESIGNCRAFT_CLI_BIN`, `IDML_RENDER_BIN`을 우선 사용합니다.
pytest 자료·출력은 저장소 tmp에 생성합니다. 저장된 OpenAPI 명세는
[docs/openapi.json](docs/openapi.json)이며 프론트엔드 계약으로 사용할 수 있습니다.
커밋 전에는 루트의 `cargo xtask ci`도 실행합니다.
