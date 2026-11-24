import { useEffect, useState } from 'react';
import {
  ArrowUpRight,
  BookOpen,
  CheckCircle2,
  Download,
  FileText,
  FolderOpen,
  Image,
  Layers3,
  MoreHorizontal,
  Plus,
  Search,
  ShieldCheck,
  Trash2,
  Upload,
  WandSparkles,
} from 'lucide-react';
import {
  assetTypes,
  bytes,
  dateLabel,
  isActive,
  type Analysis,
  type Article,
  type Asset,
  type Collection,
  type Job,
  type Policy,
  type Run,
  type Template,
} from './api/client';
import {
  AssetImage,
  Badge,
  DownloadFiles,
  Empty,
  Field,
  FormError,
  JsonViewer,
  useApi,
  useBlob,
} from './components';
import { jobIdentity } from './JobView';

export function JobCard({ job, open }: { job: Job; open: () => void }) {
  const identity = jobIdentity(job);
  const attempt =
    job.data.attempts.find((a) => a.number === job.data.accepted_attempt) ||
    job.data.attempts.filter((a) => a.status === 'succeeded').at(-1);
  const file = attempt?.files.find((f) => f.name === 'layout.png');
  const { url } = useBlob(file?.download_url);
  const snapshot = job.data.snapshot as {
    articles?: unknown[];
    request?: { photos?: { asset_ids: string[] }[] };
  };
  return (
    <button className="job-card" onClick={open}>
      <div className="job-card-top">
        <span className="paper-icon">
          <FileText size={19} />
        </span>
        <Badge status={job.data.status} />
      </div>
      <div className="job-card-body">
        <div>
          <span className="card-eyebrow">{identity.issue}호</span>
          <h3>
            {identity.printed_page}면 <span>{identity.section}</span>
          </h3>
          <p>
            {snapshot.articles?.length || 0}개 기사 <i />
            사진 {snapshot.request?.photos?.reduce((n, p) => n + p.asset_ids.length, 0) || 0}장
          </p>
        </div>
        <div className={`page-miniature ${url ? 'has-preview' : ''}`} aria-hidden="true">
          {url ? (
            <img src={url} alt="" />
          ) : (
            <>
              <b />
              <div>
                <span />
                <span />
                <span />
              </div>
              <em />
              <div>
                <span />
                <span />
                <span />
              </div>
            </>
          )}
        </div>
      </div>
      <div className="job-card-foot">
        <span>{dateLabel(job.updated_at)} 수정</span>
        <span>{job.data.attempts.length}회 시도</span>
      </div>
    </button>
  );
}

export function Dashboard({
  jobs,
  articleTotal,
  templateTotal,
  newJob,
  newProject,
  hasProject,
  openJob,
  goArticles,
  goLibrary,
  configured,
  more,
}: {
  jobs: Collection<Job>;
  articleTotal: number;
  templateTotal: number;
  newJob: () => void;
  newProject: () => void;
  hasProject: boolean;
  openJob: (job: Job) => void;
  goArticles: () => void;
  goLibrary: () => void;
  configured: boolean;
  more: () => void;
}) {
  const [filter, setFilter] = useState('all');
  const waiting = jobs.items.filter((j) => j.data.status === 'succeeded').length;
  const working = jobs.items.filter((j) =>
    ['awaiting_plan', 'awaiting_input', 'queued', 'running'].includes(j.data.status),
  ).length;
  const shown = jobs.items.filter(
    (j) =>
      filter === 'all' ||
      (filter === 'review' && j.data.status === 'succeeded') ||
      (filter === 'working' &&
        ['awaiting_plan', 'awaiting_input', 'queued', 'running'].includes(j.data.status)),
  );
  return (
    <>
      <div className="page-heading">
        <div>
          <span className="eyebrow">EDITORIAL WORKSPACE</span>
          <h1>오늘의 지면을 만듭니다.</h1>
          <p>원고를 모으고, 지면을 편집하고, 마지막 한 줄까지 확인하세요.</p>
        </div>
        <button className="button primary" onClick={hasProject ? newJob : newProject}>
          <Plus size={18} />
          {hasProject ? '새 지면 만들기' : '신문 프로젝트 만들기'}
        </button>
      </div>
      <div className="metrics">
        <button onClick={goArticles}>
          <span className="metric-icon">
            <FileText size={21} />
          </span>
          <div>
            <span>등록된 원고</span>
            <strong>
              {articleTotal}
              <small>개</small>
            </strong>
          </div>
          <span className="metric-label">원고 보관함</span>
        </button>
        <button onClick={() => setFilter('working')}>
          <span className="metric-icon purple">
            <Layers3 size={21} />
          </span>
          <div>
            <span>편집 진행 중</span>
            <strong>
              {working}
              <small>면</small>
            </strong>
          </div>
          <span className="metric-label">불러온 작업 기준</span>
        </button>
        <button onClick={() => setFilter('review')}>
          <span className="metric-icon green">
            <FileText size={21} />
          </span>
          <div>
            <span>검수 대기</span>
            <strong>
              {waiting}
              <small>면</small>
            </strong>
          </div>
          <span className="metric-label">불러온 작업 기준</span>
        </button>
      </div>
      <div className="dashboard-grid">
        <section className="jobs-section">
          <div className="section-heading">
            <h2>
              편집 작업 <span>{jobs.total}</span>
            </h2>
            <div className="segmented">
              {[
                ['all', '전체'],
                ['working', '진행 중'],
                ['review', '검수 대기'],
              ].map(([key, label]) => (
                <button
                  key={key}
                  className={filter === key ? 'active' : ''}
                  onClick={() => setFilter(key)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          {shown.length ? (
            <div className="job-grid">
              {shown.map((job) => (
                <JobCard key={job.id} job={job} open={() => openJob(job)} />
              ))}
            </div>
          ) : (
            <div className="empty-workspace">
              <Empty
                title={
                  hasProject
                    ? filter === 'all'
                      ? '첫 지면을 만들어보세요.'
                      : '해당 상태의 작업이 없습니다.'
                    : '첫 신문 프로젝트를 시작해보세요.'
                }
              >
                {hasProject
                  ? '등록한 원고와 템플릿으로 이번 호의 지면을 편집할 수 있습니다.'
                  : '신문별로 자료와 편집 규칙, 작업 이력을 한곳에 모읍니다.'}
              </Empty>
              <div className="empty-action">
                <button className="button" onClick={hasProject ? newJob : newProject}>
                  <Plus size={16} />
                  {hasProject ? '새 지면 만들기' : '프로젝트 만들기'}
                </button>
              </div>
            </div>
          )}
          {jobs.items.length < jobs.total && (
            <button className="load-more" onClick={more}>
              작업 더 불러오기 ({jobs.items.length}/{jobs.total})
            </button>
          )}
        </section>
        <aside className="desk-aside">
          <div className="workflow-card">
            <div className="section-heading">
              <h2>지면 완성까지</h2>
              <BookOpen size={18} />
            </div>
            {[
              {
                icon: FileText,
                title: '원고와 사진 준비',
                detail: '기사의 원문과 관련 자료를 모읍니다.',
              },
              {
                icon: Layers3,
                title: '템플릿과 사용 여부 확인',
                detail: '사진·광고에 필요한 공간을 정합니다.',
              },
              {
                icon: WandSparkles,
                title: '지면 편집',
                detail: '배치 계획으로 실제 편집을 실행합니다.',
              },
              {
                icon: CheckCircle2,
                title: 'PDF 검수와 최종 채택',
                detail: '직접 확인한 결과를 최종본으로 남깁니다.',
              },
            ].map(({ icon: Icon, title, detail }) => (
              <div className="workflow-step" key={title}>
                <span>
                  <Icon size={18} />
                </span>
                <div>
                  <strong>{title}</strong>
                  <p>{detail}</p>
                </div>
              </div>
            ))}
          </div>
          <div className="model-card">
            <span className="model-symbol">
              <WandSparkles size={22} />
            </span>
            <h3>{configured ? '편집 모델 연결됨' : '모델 연결을 준비하고 있어요'}</h3>
            <p>
              {configured
                ? '작업에서 자동 편집을 요청할 수 있습니다.'
                : '모델 없이도 원고와 정책을 준비하고 외부 배치 계획으로 편집할 수 있습니다.'}
            </p>
            <span className={`badge ${configured ? 'status-accepted' : 'status-awaiting_plan'}`}>
              {configured ? '사용 가능' : '모델 미연결'}
            </span>
          </div>
          <button className="template-shortcut" onClick={goLibrary}>
            <Layers3 size={20} />
            <span>
              <strong>편집 템플릿</strong>
              <small>{templateTotal}개 등록됨</small>
            </span>
            <Plus size={17} />
          </button>
        </aside>
      </div>
    </>
  );
}

export function ArticlesView({
  articles,
  create,
  edit,
  run,
  more,
}: {
  articles: Collection<Article>;
  create: () => void;
  edit: (article: Article) => void;
  run: Run;
  more: () => void;
}) {
  const api = useApi();
  const [query, setQuery] = useState('');
  const shown = articles.items.filter((a) =>
    `${a.data.title} ${a.data.reporter || ''}`.includes(query),
  );
  return (
    <>
      <div className="page-heading">
        <div>
          <span className="eyebrow">ARTICLE LIBRARY</span>
          <h1>원고 보관함</h1>
          <p>기사 원문과 사진·캡션을 준비합니다. 실제 지면의 사진 사용은 작업마다 선택합니다.</p>
        </div>
        <button className="button primary" onClick={create}>
          <Plus size={17} />새 원고 등록
        </button>
      </div>
      <div className="list-toolbar">
        <strong>
          전체 원고 <span>{articles.total}</span>
        </strong>
        <label className="search">
          <Search size={17} />
          <input
            aria-label="원고 검색"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="불러온 원고 제목·기자명 검색"
          />
        </label>
      </div>
      {shown.length ? (
        <div className="article-grid">
          {shown.map((a) => (
            <article className="article-card" key={a.id}>
              <div className="article-topline">
                <span className="tag">
                  {a.data.importance === 'lead'
                    ? '주기사'
                    : a.data.importance === 'brief'
                      ? '짧은 기사'
                      : '기사'}
                </span>
                <button
                  className="icon-button"
                  aria-label={`${a.data.title} 삭제`}
                  onClick={() => {
                    if (
                      confirm('이 원고를 삭제할까요? 작업에서 참조 중인 원고는 삭제할 수 없습니다.')
                    )
                      void run(() => api.remove(a.id), '원고를 삭제했습니다.');
                  }}
                >
                  <Trash2 size={16} />
                </button>
              </div>
              <button className="article-open" onClick={() => edit(a)}>
                <h2>{a.data.title}</h2>
                {a.data.subtitle && <h3>{a.data.subtitle}</h3>}
                <p>{a.data.body.slice(0, 220)}</p>
              </button>
              <div className="article-meta">
                <span>{a.data.reporter || '기자명 미입력'}</span>
                <span>{a.data.body.length.toLocaleString()}자</span>
                <span>
                  <Image size={14} />
                  {a.data.photos?.length || 0}
                </span>
              </div>
              <button className="article-edit" onClick={() => edit(a)}>
                원고 확인·수정
              </button>
            </article>
          ))}
        </div>
      ) : (
        <Empty title={query ? '검색 결과가 없습니다.' : '아직 등록된 원고가 없습니다.'}>
          {query
            ? '다른 검색어를 입력하거나 원고를 더 불러오세요.'
            : '제목과 본문을 입력하고 관련 사진을 함께 연결해보세요.'}
        </Empty>
      )}
      {articles.items.length < articles.total && (
        <button className="load-more" onClick={more}>
          원고 더 불러오기 ({articles.items.length}/{articles.total})
        </button>
      )}
    </>
  );
}

export function LibraryView({
  assets,
  templates,
  analyses,
  upload,
  newTemplate,
  analyze,
  extract,
  importTemplate,
  run,
  more,
}: {
  assets: Collection<Asset>;
  templates: Collection<Template>;
  analyses: Collection<Analysis>;
  upload: () => void;
  newTemplate: () => void;
  analyze: () => void;
  extract: () => void;
  importTemplate: (analysis: Analysis) => void;
  run: Run;
  more: (kind: 'asset' | 'template' | 'analysis') => void;
}) {
  const api = useApi();
  const [tab, setTab] = useState('assets');
  const [filter, setFilter] = useState('all');
  const [json, setJson] = useState<{ title: string; path: string } | null>(null);
  const shown = assets.items.filter((a) => filter === 'all' || a.data.type === filter);
  return (
    <>
      <div className="page-heading">
        <div>
          <span className="eyebrow">SOURCE & TEMPLATES</span>
          <h1>자료·템플릿</h1>
          <p>원본 자료를 분석하고 지면 편집을 시작할 템플릿을 준비합니다.</p>
        </div>
        <button className="button primary" onClick={upload}>
          <Upload size={17} />
          자료 업로드
        </button>
      </div>
      <div className="tabs">
        <button className={tab === 'assets' ? 'active' : ''} onClick={() => setTab('assets')}>
          자료 <span>{assets.total}</span>
        </button>
        <button className={tab === 'templates' ? 'active' : ''} onClick={() => setTab('templates')}>
          템플릿 <span>{templates.total}</span>
        </button>
        <button className={tab === 'analysis' ? 'active' : ''} onClick={() => setTab('analysis')}>
          분석·추출 작업 <span>{analyses.total}</span>
        </button>
      </div>
      {tab === 'assets' && (
        <>
          <div className="list-toolbar">
            <select
              aria-label="자료 종류 필터"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            >
              <option value="all">모든 자료</option>
              {Object.entries(assetTypes).map(([k, v]) => (
                <option key={k} value={k}>
                  {v}
                </option>
              ))}
            </select>
            <div className="heading-actions">
              <button className="button" onClick={analyze}>
                <WandSparkles size={16} />
                원본 분석
              </button>
              <button className="button" onClick={extract}>
                <Layers3 size={16} />빈 템플릿 추출
              </button>
            </div>
          </div>
          {shown.length ? (
            <div className="assets-grid">
              {shown.map((a) => (
                <article className="asset-card" key={a.id}>
                  <div className="asset-preview">
                    {a.data.type === 'photo' ? (
                      <AssetImage id={a.id} alt={a.data.original_name} />
                    ) : (
                      <>
                        <FileText size={32} strokeWidth={1.3} />
                        <span>{a.data.original_name.split('.').at(-1)?.toUpperCase()}</span>
                      </>
                    )}
                  </div>
                  <div className="asset-info">
                    <h3 title={a.data.original_name}>{a.data.original_name}</h3>
                    <p>
                      {assetTypes[a.data.type]} · {bytes(a.data.size)}
                    </p>
                    <div>
                      <button
                        className="text-button"
                        onClick={() =>
                          void run(() =>
                            api.download(`/api/assets/${a.id}/download`, a.data.original_name),
                          )
                        }
                      >
                        <Download size={14} />
                        다운로드
                      </button>
                      <button
                        className="icon-button"
                        aria-label={`${a.data.original_name} 삭제`}
                        onClick={() => {
                          if (confirm('이 자료를 삭제할까요? 참조 중인 자료는 삭제할 수 없습니다.'))
                            void run(() => api.remove(a.id), '자료를 삭제했습니다.');
                        }}
                      >
                        <Trash2 size={15} />
                      </button>
                    </div>
                  </div>
                </article>
              ))}
            </div>
          ) : (
            <Empty title="아직 등록된 자료가 없습니다.">
              원본 IDML, 사진, 참고 PDF 또는 외부 폰트를 업로드하세요.
            </Empty>
          )}
          {assets.items.length < assets.total && (
            <button className="load-more" onClick={() => more('asset')}>
              자료 더 불러오기 ({assets.items.length}/{assets.total})
            </button>
          )}
        </>
      )}
      {tab === 'templates' && (
        <>
          <div className="list-toolbar">
            <p className="hint">
              원본의 관찰은 가이드로 보존하고, 템플릿은 필요한 경우에만 추가합니다.
            </p>
            <button className="button" onClick={newTemplate}>
              <Plus size={16} />
              템플릿 등록
            </button>
          </div>
          {templates.items.length ? (
            <div className="template-grid">
              {templates.items.map((t) => (
                <article className="template-card" key={t.id}>
                  <div className="template-icon">
                    <Layers3 size={27} />
                  </div>
                  <div>
                    <h3>{t.data.name}</h3>
                    <p>
                      내부 페이지 {t.data.page_index || 0} · 광고 자리{' '}
                      {Object.keys(t.data.ad_slots || {}).length}곳
                    </p>
                    <details>
                      <summary>가이드·광고 자리 확인</summary>
                      <p className="preserve-text">{t.data.guide || '등록된 가이드가 없습니다.'}</p>
                      {Object.entries(t.data.ad_slots || {}).map(([name, rect]) => (
                        <p key={name}>
                          {name}: {rect.width} × {rect.height} pt · ({rect.x}, {rect.y})
                        </p>
                      ))}
                    </details>
                  </div>
                  <button
                    className="icon-button"
                    aria-label={`${t.data.name} 삭제`}
                    onClick={() => {
                      if (confirm('이 템플릿을 삭제할까요?'))
                        void run(() => api.remove(t.id), '템플릿을 삭제했습니다.');
                    }}
                  >
                    <Trash2 size={16} />
                  </button>
                </article>
              ))}
            </div>
          ) : (
            <Empty
              title="편집 템플릿을 준비해주세요."
              action={
                <button className="button" onClick={newTemplate}>
                  <Plus size={15} />
                  템플릿 등록
                </button>
              }
            >
              빈 IDML을 올려 등록하거나 원본에서 템플릿을 추출할 수 있습니다.
            </Empty>
          )}
          {templates.items.length < templates.total && (
            <button className="load-more" onClick={() => more('template')}>
              템플릿 더 불러오기
            </button>
          )}
        </>
      )}
      {tab === 'analysis' && (
        <>
          {analyses.items.length ? (
            <div className="analysis-list">
              {analyses.items.map((a) => {
                const extract = !!a.data.snapshot.extract_template;
                const files = a.data.files || [];
                return (
                  <article className="analysis-card" key={a.id}>
                    <div className="section-heading">
                      <div>
                        <h3>{extract ? '빈 템플릿 추출' : '원본 지면 분석'}</h3>
                        <p>
                          {dateLabel(a.created_at)} · {a.id.slice(0, 8)}
                        </p>
                      </div>
                      <Badge
                        status={a.data.status}
                        label={
                          a.data.status === 'succeeded'
                            ? '완료'
                            : a.data.status === 'running'
                              ? '분석 중'
                              : undefined
                        }
                      />
                    </div>
                    {a.data.error && <div className="error-banner">{a.data.error}</div>}
                    {isActive(a.data.status) && (
                      <button
                        className="text-button"
                        onClick={() =>
                          void run(
                            () => api.send(`/api/resources/${a.id}/cancel`),
                            '취소를 요청했습니다.',
                          )
                        }
                      >
                        작업 취소
                      </button>
                    )}
                    <DownloadFiles files={files} run={run} />
                    <div className="heading-actions">
                      {files
                        .filter((f) => f.name.startsWith('structure-'))
                        .map((f) => (
                          <button
                            className="button small"
                            key={f.name}
                            onClick={() =>
                              setJson({
                                title: '기사 연결·클리핑·구분선 관찰',
                                path: f.download_url,
                              })
                            }
                          >
                            구조 관찰 보기
                          </button>
                        ))}
                      {extract && a.data.status === 'succeeded' && (
                        <button className="button primary small" onClick={() => importTemplate(a)}>
                          추출 결과를 템플릿으로 등록
                        </button>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          ) : (
            <Empty title="분석·추출 작업이 없습니다.">
              자료 탭에서 원본 분석 또는 빈 템플릿 추출을 시작하세요.
            </Empty>
          )}
          {analyses.items.length < analyses.total && (
            <button className="load-more" onClick={() => more('analysis')}>
              작업 더 불러오기
            </button>
          )}
        </>
      )}
      {json && <JsonViewer {...json} close={() => setJson(null)} />}
    </>
  );
}

export function PolicyView({
  policy,
  project,
  run,
  busy,
  onDirty,
}: {
  policy: Policy;
  project: string;
  run: Run;
  busy: boolean;
  onDirty: (value: boolean) => void;
}) {
  const api = useApi();
  const [text, setText] = useState(policy.data.text);
  const [version, setVersion] = useState(policy.version);
  const [exceptions, setExceptions] = useState(
    Object.entries(policy.data.page_exceptions || {}).map(([page, rules]) => ({
      page,
      text: rules.join('\n'),
    })),
  );
  const [error, setError] = useState('');
  const lines = (value: string) =>
    value
      .split('\n')
      .map((s) => s.trim())
      .filter((s) => s && !s.startsWith('#'));
  const dirty =
    text !== policy.data.text ||
    JSON.stringify(exceptions) !==
      JSON.stringify(
        Object.entries(policy.data.page_exceptions || {}).map(([page, rules]) => ({
          page,
          text: rules.join('\n'),
        })),
      );
  useEffect(() => {
    onDirty(dirty);
    return () => onDirty(false);
  }, [dirty, onDirty]);
  return (
    <>
      <div className="page-heading">
        <div>
          <span className="eyebrow">EDITORIAL POLICY</span>
          <h1>편집 규칙</h1>
          <p>
            사용자가 직접 정한 규칙만 적용합니다. 분석 관찰을 전역 규칙으로 자동 등록하지 않습니다.
          </p>
        </div>
        <span className="policy-origin">
          <ShieldCheck size={16} />
          {policy.data.origin === 'user_authored_file'
            ? '사용자 규칙 파일'
            : policy.version
              ? `프로젝트 정책 v${policy.version}`
              : '정책 미등록'}
        </span>
      </div>
      <form
        className="policy-layout"
        onSubmit={(e) => {
          e.preventDefault();
          setError('');
          if (
            exceptions.some((p) => !/^\d+$/.test(p.page) || Number(p.page) < 1) ||
            new Set(exceptions.map((p) => String(Number(p.page)))).size !== exceptions.length
          ) {
            setError('면 번호는 1 이상의 숫자로, 중복 없이 입력해주세요.');
            return;
          }
          void run(async () => {
            const saved = await api.send<Policy>(
              `/api/projects/${project}/policy`,
              {
                expected_version: version,
                text,
                page_exceptions: Object.fromEntries(
                  exceptions.map((p) => [String(Number(p.page)), lines(p.text)]),
                ),
              },
              'PUT',
            );
            setVersion(saved.version);
          }, '사용자가 작성한 프로젝트 정책을 저장했습니다.');
        }}
      >
        <section className="policy-editor">
          <div className="section-heading">
            <h2>사용자 전역 규칙</h2>
            <span>{lines(text).length}개 규칙</span>
          </div>
          <p className="hint">
            한 줄에 규칙 하나씩 직접 작성하세요. 빈 줄과 #으로 시작하는 줄은 제외합니다.
          </p>
          <textarea
            className="policy-text"
            aria-label="사용자 전역 규칙"
            rows={15}
            maxLength={262_144}
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="이 신문에 적용할 사용자 규칙을 한 줄씩 입력하세요."
          />
          <div className="section-heading">
            <h2>승인한 면별 예외</h2>
            <button
              type="button"
              className="button small"
              onClick={() => setExceptions((p) => [...p, { page: '', text: '' }])}
            >
              <Plus size={14} />
              예외 추가
            </button>
          </div>
          <p className="hint">
            예외가 필요한 면의 실제 면 번호와 사용자가 승인한 내용을 작성합니다.
          </p>
          {exceptions.map((p, i) => (
            <div className="exception-row" key={i}>
              <Field label="실제 면 번호">
                <input
                  required
                  type="number"
                  min={1}
                  max={999}
                  value={p.page}
                  onChange={(e) =>
                    setExceptions((prev) =>
                      prev.map((v, n) => (n === i ? { ...v, page: e.target.value } : v)),
                    )
                  }
                />
              </Field>
              <Field label="승인한 예외 (한 줄에 하나)">
                <textarea
                  rows={3}
                  value={p.text}
                  onChange={(e) =>
                    setExceptions((prev) =>
                      prev.map((v, n) => (n === i ? { ...v, text: e.target.value } : v)),
                    )
                  }
                />
              </Field>
              <button
                type="button"
                className="icon-button"
                aria-label={`면별 예외 ${i + 1} 삭제`}
                onClick={() => setExceptions((prev) => prev.filter((_, n) => n !== i))}
              >
                <Trash2 size={17} />
              </button>
            </div>
          ))}
          {version !== policy.version && (
            <div className="info-box">
              서버 정책이 변경되었습니다. 현재 입력을 유지하고 있습니다. 저장 시 버전을 확인하세요.{' '}
              <button
                type="button"
                className="text-button"
                onClick={() => {
                  if (!dirty || confirm('현재 입력 대신 서버 정책을 불러올까요?')) {
                    setText(policy.data.text);
                    setExceptions(
                      Object.entries(policy.data.page_exceptions || {}).map(([page, rules]) => ({
                        page,
                        text: rules.join('\n'),
                      })),
                    );
                    setVersion(policy.version);
                  }
                }}
              >
                서버 정책 다시 불러오기
              </button>
            </div>
          )}
          <FormError message={error} />
          <div className="policy-actions">
            <span>{dirty ? '저장하지 않은 변경사항' : '서버 정책과 같습니다.'}</span>
            <button className="button primary" disabled={busy || !dirty}>
              프로젝트 정책으로 저장
            </button>
          </div>
        </section>
        <aside className="policy-explainer">
          <ShieldCheck size={26} />
          <h3>규칙과 관찰을 구분합니다.</h3>
          <p>
            이곳의 내용은 사용자가 직접 작성한 정책입니다. 원본에서 분석한 서식이나 배치 사례는
            자료·템플릿에서 확인합니다.
          </p>
          <hr />
          <h4>작업마다 보존</h4>
          <p>정책을 바꿔도 이미 만든 편집 작업의 스냅샷은 바뀌지 않습니다.</p>
          <h4>PDF에서 확인</h4>
          <p>
            자연어 규칙은 자동 검사만으로 통과 처리하지 않습니다. 검수할 때 근거를 직접 기록하세요.
          </p>
          <h4>원본 파일 보존</h4>
          <p>
            저장은 프로젝트의 정책 버전을 만듭니다. 서버의 원래 규칙 파일을 자동 수정하지 않습니다.
          </p>
        </aside>
      </form>
    </>
  );
}
