# 웹 모노레포 구조

`codex/web-editorial-wrapper`에서 프론트엔드와 백엔드를 한 저장소에 관리합니다.

```text
frontend/                  React·TypeScript 편집실, Vite 개발 서버
backend/
  render_api/              FastAPI 서버, 작업 큐, 모델 어댑터, CLI 실행
  tests/                   API·네이티브 통합 테스트
  docs/openapi.json        프론트엔드가 사용할 API 계약
  pyproject.toml
  uv.lock
apps/idml-render/          기존 Rust 렌더 실행 파일 소스
cli/                       기존 Rust 편집 CLI
crates/                    공용 Rust 엔진
scripts/                   분석·가이드 생성 도구
tmp/                       중간 결과·캐시·시험 기록
test/output/               요청받은 최종 편집 결과
```

기존 `apps/render-api/`는 `backend/`로 이동했습니다. Python 모듈명 `render_api`와
HTTP 경로는 유지합니다. Rust 엔진을 복사하거나 백엔드 안에 별도 Cargo 작업공간을 만들지 않습니다.
웹 전용 의존성은 각 폴더에서 관리합니다. 프론트엔드는 실제 API에 연결해 원고·자료 등록,
편집 작업 생성, PDF 검수와 최종 채택까지 실행합니다. 모델 미연결 시 배치 계획을 직접 제출합니다.

## 백엔드 실행

저장소 루트에서 실행합니다. Python 3.11 이상, uv, 네이티브 실행 파일과 pdftoppm이 필요합니다.

```powershell
$env:UV_PROJECT_ENVIRONMENT = "$PWD/tmp/venvs/editorial-api"
$env:UV_CACHE_DIR = "$PWD/tmp/uv-cache"
uv sync --project backend --locked

$env:DESIGNCRAFT_CLI_BIN = 'target/debug/designcraft-cli.exe'
$env:IDML_RENDER_BIN = 'target/debug/idml-render.exe'
$env:IDML_API_TOKEN = '<choose-a-local-token>'
uv run --project backend --locked python -m render_api
```

실행은 `http://127.0.0.1:8000`, 대화형 명세는 `/docs`입니다.
서버 설정의 상대 경로는 실행 위치에 관계없이 저장소 루트를 기준으로 해석합니다.
따라서 `backend/`로 이동해 `uv run --locked python -m render_api`로 실행해도
같은 Rust 실행 파일, 사용자 규칙과 작업 저장소를 사용합니다.

## 프론트엔드 실행

백엔드를 실행한 뒤 별도 터미널에서 실행합니다. Node.js 22.12 이상이 필요합니다.

```powershell
$env:npm_config_cache = "$PWD/tmp/npm-cache"
npm --prefix frontend ci
npm --prefix frontend run dev
```

웹 주소는 `http://127.0.0.1:5173`입니다. API는 기본적으로 8000번 포트로 프록시됩니다.
다른 포트면 `frontend/.env.example`을 `frontend/.env`로 복사하고
`DESIGNCRAFT_API_URL`을 변경합니다. 서버에 토큰이 있다면 화면의 **연결 설정**에 입력합니다.
브라우저 번들에 토큰을 넣지 않으며 새로고침 후에는 다시 입력합니다.

`npm --prefix frontend run build`는 타입 검사와 빌드를 실행하고 결과를 `tmp/web-dist/`에 만듭니다.
배포할 때는 정적 파일과 `/api`, `/renders`를 같은 origin으로 라우팅합니다. 배포 작업은 포함하지 않습니다.

[백엔드 실행·API 안내](backend/README.md)와 [프론트엔드 연결 기준](frontend/README.md)을 참고합니다.

Docker 실행과 Caddy의 정적 파일/API 프록시, 선택적 도메인 HTTPS 설정은
[배포 구성 안내](deploy/README.md)에 있습니다. 기본 Compose는 로컬 `127.0.0.1:8080`에만 연결합니다.
