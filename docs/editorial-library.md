# 같은 면 번호별 가이드·IDML 템플릿

## 기사 구성과 PDF 비교 근거

완성 묶음 공개는 원자적 디렉토리 이동을 유지합니다. Windows의 일시적 공유 잠금은 최대 8회,
약 1.25초 범위에서 재시도하며, 영구 오류나 기존 목적지가 있으면 복사·삭제로 우회하지 않고 실패합니다.

관찰의 `editorial_structure.article_graph`는 기사 후보별 본문 story/thread와
제목·부제·사진·캡션·기자명 연결을 구분합니다. source thread는 직접 근거이며 다른 story의
소속은 용어·그룹·공간 신호를 남긴 후보입니다. 떨어진 본문도 유지하고 PDF 객체 순서를
읽기 순서로 쓰지 않습니다. `rules.json.article_composition`은 원본별 근거 색인이며 호별 기사를
자동 합치지 않습니다. 템플릿의 `publication_identity`는 기준 호·관찰·현재 작업 지시를 분리하고
머리말 재사용 전 검토를 요구합니다. 기존 분석은 새 네이티브 줄/클립/부모 텍스트 근거를 얻으려면 재분석해야 합니다.

별도 비교에는 번들 PDF Python으로 `scripts/compare_editorial.py`를 실행합니다.
`--reference-analysis`, `--edited-analysis`, `--reference-pdf`, `--edited-pdf`, `--output tmp/작업/comparison.json`을
지정하고, 네이티브 내부 페이지는 `--reference-page-index`/`--edited-page-index`, PDF 내부 페이지는
`--reference-pdf-page-index`/`--edited-pdf-page-index`로 각각 1부터 지정합니다.
`--assets-dir test/article`은 제공 파일의 픽셀 크기를 별도 기록합니다. `--job-context`는
`current_instructions: [{field, value, source}]`와 `template_reference`를 가진 작업별 JSON입니다.
이 지시와 비교 관찰은 사용자 전역 규칙·승인 예외를 수정하지 않습니다.
`pdf_evidence.py --in 입력.pdf --output tmp/작업/pdf.json`으로 PDF만 판독할 수도 있습니다.
내장 이미지 픽셀·변환된 영역·클립 후 영역은 별개이며, 임의 클립은 미측정입니다.

기본 단위는 **신문 → 실제 면 번호 → 호수별 원본 관찰**입니다.
면별 원본 관찰과 변형은 서로 분리합니다. 별도의 [신문 전역 규칙 계층](editorial-policy.md)이
사용자가 직접 작성한 전역 규칙과 면별 예외를 관리합니다. 분석에서 전역 후보·초안을 만들지 않습니다.
`test/`는 편집 에이전트의 입력과 최종 결과 영역입니다.

## 입력과 실행

두 Python 빌더 모두 `--font-dir ".\test\fonts"`를 지원합니다. 원본 분석 렌더러와
템플릿 내보내기·미리보기 CLI에 같은 폴더를 전달합니다. 폰트 설치 없이 외부 파일을 읽으며
기존 분석 JSON의 폰트 가용성·대체 조판 측정치를 갱신하려면 원본 IDML을 다시 분석해야 합니다.

Windows CMD, 저장소 루트 기준 상대 경로입니다.

```cmd
cargo build -p idml-render -p designcraft-cli
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\outputs\page-guides" --template-cli ".\target\debug\designcraft-cli.exe"
```

`--library`는 기존 출력 루트·실행 폴더·`latest.json`·`library.json`입니다.
보존된 원본별 분석 JSON을 읽어 새 가이드를 만듭니다. 예전의 잘못된 면 이름이나 전역 규칙을 재집계하지 않습니다.
원본 분석 파일은 바이트 그대로 새 묶음에도 보관합니다.
IDML 템플릿을 만들 때만 원본 IDML을 다시 열며 그 SHA-256이 분석 시점과 일치하는지 전후로 검사합니다.
입력 라이브러리 트리와 독립 출력 트리는 별개여야 합니다.

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\tmp\page-guides-23" --page 23
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\tmp\page-rules-only" --no-idml-templates
```

원본부터 분석하는 파이프라인:

```cmd
cargo build --release -p idml-render -p designcraft-cli
python -X utf8 scripts\build_editorial_library.py --input ".\corpus\newspapers\옥천신문" --output ".\outputs\editorial-library" --newspaper "옥천신문"
```

호수별 폴더의 `1면.idml`, `22면,23면.idml`, `23면 폴더/layout.idml` 등을 지원합니다.
기존 분석 JSON은 `--input-format json`으로 읽습니다. JSON만 있고 원본 IDML을 찾을 수 없다면 실제 IDML을 만들었다고 주장하지 않습니다.
전체 파이프라인의 면별 묶음은 `run-.../page-guides/` 아래에 생깁니다.
기존 분석에서 생성하는 독립 실행은 `run-.../` 자체가 면별 묶음입니다.

## 실제 면 번호와 내부 페이지

세 번호를 구분합니다.

| 번호 | 예 | 사용처 |
|---|---|---|
| 실제 신문 면 번호 | 23면 | 가이드 선택·같은 면의 여러 호 비교 |
| IDML 내부 위치, 1부터 | 세 번째 페이지 | 관찰 provenance, PDF 페이지 선택 |
| MCP 렌더 위치, 0부터 | page=2 | 원본에서 세 번째 페이지 미리보기 |

파일 내부 순서를 실제 면 번호로 대체하지 않습니다. 매핑 우선순위는 다음과 같습니다.

1. SHA-256으로 원본을 확인한 명시적 `--page-map`.
2. 파일·포장 폴더에서 읽은 번호 목록과 내부 페이지 수가 일치하면 그 순서.
3. 수가 다르지만 빈 요소/날짜 정보만 있는 보조 페이지 후보를 제외한 수가 번호 수와 일치하면 그 순서.
4. 그 외에는 경로의 번호와 일치하는 상·하단 숫자 프레임을 보강 근거로 사용.

모호한 페이지나 경로/숫자 프레임 충돌은 집계에 넣지 않습니다. 보조 페이지 후보도 삭제하지 않습니다.
빈 관찰을 원래 비어 있던 인쇄 지면이라고 단정하지 않습니다.
`page_identity`에 방법·원래 번호 목록·숫자 프레임 근거·검토 상태를 모두 남깁니다.
보조 페이지 필터링과 경로 순서의 대응은 추정이며 완전한 원본 의미 판독이 아닙니다.

수정이 필요한 경우 `identity_review.json`에서 원본 정보를 가져와 별도 JSON을 만듭니다.

```json
{
  "schema_version": 1,
  "assignments": [
    {"document_id": "실제 doc-ID", "source_sha256": "실제 64자리 SHA-256", "document_page_index": 3, "page_number": 23}
  ]
}
```

```cmd
python -X utf8 scripts\build_page_guides.py --library ".\outputs\editorial-library" --output ".\outputs\page-guides-reviewed" --page-map ".\corpus\page-map.json"
```

없는 내부 페이지·중복 지정·변경된 원본 해시는 거부합니다. `page_number: null`은 명시적 미지정입니다.

## 결과 파일

| 파일 | 내용 |
|---|---|
| `latest.json`, `README.md` | 완료된 실행과 면 번호 선택 |
| `index.json` | 원본·각 관찰·면별 경로·실제 IDML 생성 상태 |
| `identity_review.json` | 번호 매핑의 가정·미확정·보조 페이지 후보 |
| `global-rules.json`, `global-guide.md` | 사용자 정책 스냅샷과 승인 규칙·적용 순서 |
| `pages/0023/effective-rules.json` | 승인된 전역 규칙과 23면 예외를 합성한 적용 목록 |
| `analyses/*.json` | 원본 분석 JSON 전체 보관본 |
| `structures/*.json` | 원본별 기사 후보·본문 연결·사진/캡션 후보·겹침/감싸기·누락/넘침 |
| `observations/doc-.../page-....json` | 각 호·원본·내부 페이지의 관찰, 원본/실제 번호, 서식과 프레임 연결 |
| `pages/0023/guide.md` | 23면 편집 가이드 |
| `pages/0023/rules.json` | 23면 안에서 집계한 공통 속성·반복값·모든 변형·분모·근거 |
| `pages/0023/examples.json` | 각 호의 23면과 원본 분석 경로 |
| `pages/0023/template.json` | 기준 사례, 서식 정의, 프레임별 후보와 실제 IDML ID 대응 |
| `pages/0023/template.idml` | 기사·사진 자리를 비운 단일 지면. ready인 경우에만 제공 |
| `pages/0023/template.png` | 템플릿을 다시 열고 렌더링한 미리보기 |

작업 중 결과는 저장소 루트 `tmp/editorial-library/` 또는 `tmp/page-guides/`에서 만들고,
실패·차단된 실행은 그곳에 남깁니다. 완료된 묶음만 지정한 출력 폴더로 옮겨 latest에 게시합니다.
최신 묶음과 모든 파일 내용이 같은 재실행은 기존 결과를 재사용하고 중복본은 `tmp/`에 남깁니다.
비교는 최대 20,000개 항목·파일당 256 MiB·전체 2 GiB 범위이며, 초과 시 중복 판정 없이 새 묶음을 보존합니다.
템플릿 내보내기·재검사 파일과 로그는 `tmp/idml-template/`, Python 바이트코드는 `tmp/pycache/`에 둡니다.
시험 실행은 `--output ".\tmp\작업명"`으로 지정합니다. 최종 분석만 `outputs/`, 최종 기사 편집만 `test/output/`에 둡니다.
전체 파이프라인의 `page-guides/index.json.source_library`는 해당 색인 기준 `../library.json`이며
독립 가이드의 값은 입력 라이브러리 절대 경로입니다. 게시 이동 뒤에도 원본 근거를 찾을 수 있습니다.
출력 폴더는 `tmp/`와 같은 파일시스템에 있어야 전체 묶음을 한 번에 옮길 수 있습니다.
latest 같은 작은 포인터의 원자적 교체용 파일은 같은 폴더에서 잠깐 생성합니다.
기존 최종 결과와 원본 의존 파일은 자동으로 이동하거나 지우지 않습니다.
면별 관찰에는 다른 면의 관찰값이 섞이지 않습니다. 승인된 전역 규칙은 별도 계층에서 상속합니다.
예전 통합 파일은 보존하지만 기본 엔트리로 사용하지 않습니다.

## 공통과 변형의 집계

### 광고 유무·점유율과 배치 조건

각 관찰의 `advertising`에는 광고 후보/검토 상태, 프레임 ID와 영역, 근거 필드,
`coverage_ratio`와 `layout_condition_id`를 기록합니다. `광고`, `ad`, `advertisement` 등의
프레임 이름·오브젝트 스타일·그래픽 파일명/원본 링크가 후보 근거입니다. 이미지 크기만으로
광고라고 판정하거나 기사 내용을 광고로 분류하지 않습니다.

- `candidate_present`: 메타데이터로 찾은 광고 후보. 점유율도 후보 프레임 기준입니다.
- `unknown`: 광고 근거를 찾지 못함. 광고 없음이나 0%로 확정하지 않습니다.
- `confirmed_present` / `confirmed_absent`: 사용자가 광고 목록 전체를 검토해 지정한 결과입니다.

점유율은 **재단 지면 전체 면적** 대비 페이지 안으로 잘라낸 광고 프레임 사각형의 합집합입니다.
중복·겹침·도련 밖 면적을 이중 계산하지 않습니다. 40% 광고라면 비광고 면적은 60%이나,
그 안에는 여백·제호·기사 외 요소도 포함됩니다. 실제 기사 조판 용량으로 단정하지 않습니다.
회전/클리핑은 사각 경계 근사이며 부모 페이지·분석에 없는 요소는 자동 측정하지 않습니다.
최대 512개 광고 영역을 넘으면 점유율은 미측정으로 표시하고 배치 반복으로 승격하지 않습니다.

같은 면 번호라도 광고 위치/점유율/검토 상태가 다르면 `rules.json`의
`advertising_layout_conditions`에 별도 조건으로 남깁니다. 정규화 광고 좌표는 소수점 네 자리로
비교하며, 조건이 다른 사례는 프레임 반복 집계와 유사 페이지 추천에서 섞지 않습니다.
일반 서식 관찰은 같은 면 전체를 계속 보존합니다. 기본 `template.idml`은
`template.json.reference_advertising`에 적힌 한 조건의 사례이며 다른 조건의 공통 템플릿이 아닙니다.
다른 조건의 기준 원본은 `layout_conditions`에서 선택합니다. 광고 후보 텍스트는 공통 고정 문구
보존 후보에서 제외하며, 과거 광고 소재를 자동으로 새 호에 복사하지 않습니다.

`--ad-map`으로 자동 후보를 보정하거나 광고 없음을 명시할 수 있습니다. 내부 페이지 위치는
1부터이며 프레임 ID는 보존된 원본 분석의 ID를 사용합니다. IDML을 열어 부모 페이지까지
시각 검토한 후 목록을 작성합니다. 빈 `ad_item_ids`는 광고 없음이라는 명시적 검토 결과입니다.

```json
{
  "schema_version": 1,
  "assignments": [
    {"document_id": "실제 doc-ID", "source_sha256": "실제 64자리 SHA-256", "document_page_index": 3, "ad_item_ids": [123, 124]}
  ]
}
```

```cmd
python -X utf8 scripts\build_page_guides.py --library outputs\editorial-library --output outputs\ad-aware-guides --ad-map corpus\ad-map.json --font-dir test\fonts
```

원본 전체 빌더도 같은 `--ad-map`을 면별 가이드 생성에 전달합니다. 변경된 원본 해시,
없는 내부 페이지/프레임, 중복 지정은 거부합니다. 기존 분석 JSON은 변경하지 않습니다.

지면 크기·여백·단 설정과 스타일의 서체·굵기·크기·행간·자간·장평·정렬·들여쓰기 등을 필드별로 비교합니다.
완전한 서식 튜플이 달라도 공통인 필드는 남깁니다. 여러 공통값이 동시에 존재하면 집합으로 보존하며 하나를 임의로 고르지 않습니다.
수치 비교 시에만 소수점 네 자리로 직렬화 오차를 흡수하고 원래 정밀도는 각 관찰과 원본 분석에 보존합니다.

빈도는 원본 SHA-256과 내부 페이지 쌍으로 중복 제거한 사례 수입니다. 반복 span·복사본은 추가 표를 주지 않습니다.
서식 필드의 분모는 그 스타일 쌍이 있는 같은 면의 사례 수이며 스타일 자체의 출현 비율도 별도로 기록합니다.
한 사례에 여러 변형이 공존할 수 있어 값별 비율의 합이 100%를 넘을 수 있습니다.

- `common`: 비교 가능한 독립 사례 전체에 관찰되고 두 호 이상에서 확인.
- `recurring`: 80% 이상에 관찰되고 두 호 이상에서 확인.
- `variant`: 반복 근거는 있으나 위 조건 미충족.
- `insufficient_evidence`: 한 원본·한 호 등 근거 부족.

모든 결과는 검토 후보이며 `approved: false`입니다. 이 범주는 편집 강제력이나 검증된 확률이 아닙니다.
여러 페이지에 걸치거나 일부 source frame이 해당 면에서 관찰되지 않은 story는 원본 서식을 보존하되 면별 규칙에서 제외합니다.

## IDML 템플릿 생성

각 면에서 관찰 프레임 수가 중앙값에 가까운 실제 사례를 기준으로 삼습니다. 미학적 최적 사례라는 점수는 부여하지 않습니다.
원본을 새 문서로 복사하고 대상 한 페이지만 분리한 뒤 일반 문서 페이지의 기사 텍스트와 사진을 비웁니다.

- 공통 짧은 고정 문구는 여러 호에서 위치와 완전한 문구가 동일하고 기사 역할의 스타일 힌트가 없는 경우만 보존 후보가 됩니다.
- 이 판단도 승인된 의미 관계가 아닙니다. 보존한 문구·근거는 template.json에서 확인할 수 있습니다.
- 부모 페이지의 요소, 네이티브 프레임·스타일 정의·잠금·여백 등은 보존합니다.
- 빈 story에는 첫 문단/문자 서식을 유지합니다. 과거의 강조·문단 변형 전체가 빈 텍스트에 보존되는 것은 아닙니다.
- 사진을 빈 프레임으로 바꾸며 기존 사진 전용 crop/transform을 새 사진의 의도라고 간주하지 않습니다. 원래 값은 관찰과 template.json에 남깁니다.
- 텍스트·도형은 같은 kind·object style·source style 쌍과 정규화 경계 좌표 0.01 이내에서 대응합니다.
  사진은 크기를 비교 조건에서 제외하고 같은 모서리 또는 중심 위치로 대응합니다. 모호한 대안은 확정하지 않습니다.
  `size_observations`에 실제 크기 변형을 보관하고 `image_size_policy: flexible_not_mandatory`로 표시합니다.
  `aspect_ratio_observations`는 대응 프레임의 가로/세로 비율 분포입니다.
  면별 `rules.json.image_geometry`는 대응하지 않는 그래픽까지 모든 사례의 프레임 크기·비율과
  가져온 원본 자연 크기·비율, crop/fitting/transform을 근거별로 보존합니다. 프레임 치수는 페이지 로컬
  AABB이므로 회전된 프레임의 실제 변 길이가 아닐 수 있습니다. 원본 크기가 없거나 0이면 비율은 미측정입니다.
  광고·장식도 포함되므로 사진 소속은 따로 확인하며, 과거 크기·비율을 강제 규칙으로 승격하지 않습니다.
  사진의 `reusable_geometry_candidate`는 false이며, 위치 대응이 반복되어도 기준 크기를 고정 규칙으로 사용하지 않습니다.
- 원본 IDML 해시 확인 → 단일 면 분리 → 위치 확인 → IDML 내보내기 → 다시 열어 위치/ID 대응 확인 → PNG 렌더링을 수행합니다.
- 교차 페이지 그룹처럼 분리하면서 프레임이 유실·이동하는 경우 조용히 생성하지 않고 `blocked`로 남깁니다.
- `file.exportTemplate`는 원본 세션을 변경하지 않습니다. IDML 왕복 후 ID는 바뀔 수 있어 실제 템플릿 ID를 따로 기록합니다.

생성된 파일도 현재 엔진이 지원하는 IDML 모델을 사용합니다. 미지원 기능·색상·효과·상속·원본 조판의 완전한 일치는 보증하지 않습니다.
부모 페이지나 분석에 노출되지 않은 요소를 신문 전체의 공통 규칙으로 확정하지 않습니다.

## 좌표와 편집

새 native 분석은 `page_address`에 내부 페이지/스프레드 위치와 페이지 원점을 제공합니다.
분석의 bounds는 페이지 로컬이고 편집 명령은 spread 좌표를 받으므로 원점을 더해야 합니다.
옛 JSON에서 원점을 복원한 척하지 않습니다. 원본을 편집할 때 `document.inspect`로 확인합니다.
생성된 단일 지면 템플릿은 MCP 렌더의 page=0으로 열며, 실제 프레임/story ID는 현재 문서에서 다시 확인합니다.

MCP는 가이드를 자동으로 읽지 않습니다. Codex가 해당 면의 guide·rules·template 설명과 새 원고를 읽고 편집 도구를 호출합니다.
사진·기사·캡션 소속과 크롭 의도는 여전히 후보이며 실제 편집 결과의 품질은 향후 `test/` 하네스에서 검증할 영역입니다.

## 호환·제한·검사

### 구분선과 글자 여백

원본 구조의 `separator_spacing`은 가로·세로 구분선 후보와 텍스트 프레임/글자 경계까지의 간격을 구분합니다.
페이지 관찰에서는 `editorial_structure.separator_spacing`, 원본 구조 파일에서는 `separator_spacing.pages`에 있습니다.
독립 문서 선과 표시된 부모 페이지의 상속 선을 별도 출처로 보존합니다. 부모 선은 표시 위치와
override/숨김 상태를 반영하며 문서 템플릿 프레임 ID로 취급하지 않습니다.
사각형 텍스트·이미지 프레임의 테두리는 독립 구분선과 구분해 위·아래·왼쪽·오른쪽 네 변을 기록합니다.
테두리와 해당 프레임 안 글자 사이의 inset도 같은 방식으로 측정합니다. 둥근 모서리나 회전된 테두리는 이 확장에서 제외합니다.

`frame_clearance_pt`는 선의 painted AABB와 텍스트 프레임 사이 간격입니다.
`glyph_clearance_pt`는 선 방향으로 투영이 겹치는 글리프 중 가장 가까운 윤곽 AABB까지의 수직 거리입니다.
음수는 두 AABB가 겹친다는 뜻이며 실제 픽셀 충돌을 인증하지 않습니다. 선 두께와
글자의 실제 조판 위치를 반영하므로 프레임이 선에 닿아도 글자 여백은 별도로 측정될 수 있습니다.

`rules.json.separator_spacing`은 모든 원본 관찰 경로와 같은 면·광고 조건·대응 구분선의 간격 분포/근거를 보존합니다.
호별 값들을 평균내거나 다른 구분선의 간격을 하나로 섞지 않으며 관찰을 승인 규칙으로 만들지 않습니다.
가이드 표는 최대 20개 항목, 각 항목의 값은 8개까지 요약하고 전체 근거는 JSON에 유지합니다.

기존 보고서의 가느다란 shape는 기하 후보로만 남깁니다. glyph 경계나 선의 칠해진 경계가 없으면
글자 여백은 미측정이며 프레임 간격을 글자 간격으로 대신하지 않습니다. 원본 IDML 재분석이 필요합니다.
곡선·대각선·문단 장식선·부모 텍스트·클리핑 등은 지원 범위 밖일 수 있고, 대체 폰트의 측정은 원본 폰트의 여백과 다를 수 있습니다.
구분선/글리프 비교는 원본당 1,000,000회, 후보 선 2,048개, 간격 기록 10,000개로 제한하며 잘린 결과는 표시합니다.
부모 선의 호별 대응도 200,000회로 제한합니다. 잘리거나 불완전한 글리프 측정은 공통 여백으로 승격하지 않습니다.
전체 라이브러리의 구분선·간격 기록은 합계 100,000개로 제한하며 초과하면 실패합니다.
단일면 템플릿 내보내기의 페이지 포함 검사도 stroke 경계를 사용해 높이/너비가 0인 선의 ID 대응을 보존합니다.

전체 신문 통합 문서는 `build_editorial_library.py --legacy-context`를 명시한 경우에만 만듭니다.
`build_editing_context.py`는 그 legacy 출력 또는 과거의 라이브러리에 사용하는 호환 도구입니다.

최대 1,000원본·1,000관찰 페이지·50,000프레임·50,000서식 레코드, JSON 파일당 32MiB,
면별 Markdown 128KiB, 면별 대응 비교 200,000회로 제한합니다. 비교가 잘리면 명시하고 반복 위치 후보로 승격하지 않습니다.
원본 IDML은 256MiB, 템플릿 CLI는 120초·로그 8MiB, 미리보기는 2천만 픽셀과 한 변 16384픽셀로 제한합니다.

```cmd
python -X utf8 -m unittest discover -s scripts/tests -v
cargo test -p idml-render
cargo xtask ci
```
