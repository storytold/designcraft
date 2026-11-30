import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertCircle,
  BookOpen,
  Check,
  ChevronDown,
  FileText,
  FolderOpen,
  History,
  LayoutDashboard,
  LoaderCircle,
  Menu,
  Plus,
  RefreshCw,
  Settings2,
  ShieldCheck,
  X,
} from 'lucide-react';
import {
  ApiClient,
  ApiError,
  type Analysis,
  type Article,
  type Asset,
  type Capabilities,
  type Collection,
  type Job,
  type Kind,
  type Notice,
  type Policy,
  type Project,
  type Run,
  type Template,
} from './api/client';
import { ClientContext, Empty } from './components';
import {
  AnalysisDialog,
  ArticleEditor,
  ArticlePackageModal,
  ConnectionModal,
  EditWizard,
  ProjectModal,
  TemplateEditor,
  UploadModal,
} from './forms';
import { JobView } from './JobView';
import { Dashboard } from './Dashboard';
import { ArticlesView, JobCard, LibraryView, PolicyView } from './views';

type View = 'desk' | 'articles' | 'library' | 'policy' | 'history' | 'job';
type Route = { view: View; id?: string };
type Workspace = {
  article: Collection<Article>;
  asset: Collection<Asset>;
  template: Collection<Template>;
  'edit-job': Collection<Job>;
  analysis: Collection<Analysis>;
};
type ModalState =
  | null
  | { type: 'connection' | 'project' | 'article-package' | 'new-job' | 'analyze' | 'extract' }
  | { type: 'upload'; initialType?: string }
  | { type: 'article'; article?: Article }
  | { type: 'template'; asset?: string };
const views = [
  ['desk', '편집실', LayoutDashboard],
  ['articles', '원고 보관함', FileText],
  ['library', '자료·템플릿', FolderOpen],
  ['policy', '편집 규칙', ShieldCheck],
  ['history', '작업 기록', History],
] as const;
const blank = <T,>(): Collection<T> => ({ items: [], total: 0, limit: 20, offset: 0 });
const initial = (): Workspace => ({
  article: blank(),
  asset: blank(),
  template: blank(),
  'edit-job': blank(),
  analysis: blank(),
});
const initialLimits: Record<Kind, number> = {
  article: 20,
  asset: 20,
  template: 20,
  'edit-job': 20,
  analysis: 20,
};
function routeFromHash(): Route {
  const path = window.location.hash.replace(/^#\/?/, '').split('/');
  if (path[0] === 'jobs' && /^[\da-f-]{32,36}$/i.test(path[1] || ''))
    return { view: 'job', id: path[1] };
  return { view: views.some((v) => v[0] === path[0]) ? (path[0] as View) : 'desk' };
}

export default function App() {
  const [token, setToken] = useState('');
  const [retry, setRetry] = useState(0);
  const api = useMemo(() => new ApiClient(token), [token, retry]);
  const [caps, setCaps] = useState<Capabilities | null>(null);
  const [connected, setConnected] = useState(false);
  const [connecting, setConnecting] = useState(true);
  const [projects, setProjects] = useState<Project[]>([]);
  const [project, setProject] = useState(() => sessionStorage.getItem('designcraft-project') || '');
  const [route, setRoute] = useState<Route>(routeFromHash);
  const [data, setData] = useState<Workspace>(initial);
  const [policy, setPolicy] = useState<Policy | null>(null);
  const [job, setJob] = useState<Job | null>(null);
  const [limits, setLimits] = useState(initialLimits);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [modal, setModal] = useState<ModalState>(null);
  const [mobile, setMobile] = useState(false);
  const busyRef = useRef(false);
  const projectRef = useRef(project);
  projectRef.current = project;
  const connectedRef = useRef(connected);
  connectedRef.current = connected;
  const sequence = useRef(0);
  const dirty = useRef(false);
  const priorHash = useRef(window.location.hash);
  const markDirty = useCallback((value: boolean) => {
    dirty.current = value;
  }, []);
  useEffect(() => {
    if (notice?.tone !== 'success') return;
    const timer = setTimeout(() => setNotice(null), 8000);
    return () => clearTimeout(timer);
  }, [notice]);
  useEffect(() => {
    const changed = () => {
      if (dirty.current && !confirm('저장하지 않은 입력이 있습니다. 이동할까요?')) {
        history.replaceState(null, '', priorHash.current || '#/desk');
        return;
      }
      dirty.current = false;
      priorHash.current = window.location.hash;
      setRoute(routeFromHash());
      setMobile(false);
    };
    const unload = (e: BeforeUnloadEvent) => {
      if (dirty.current) {
        e.preventDefault();
        e.returnValue = '';
      }
    };
    window.addEventListener('hashchange', changed);
    window.addEventListener('beforeunload', unload);
    return () => {
      window.removeEventListener('hashchange', changed);
      window.removeEventListener('beforeunload', unload);
    };
  }, []);
  const navigate = (view: View, id?: string) => {
    window.location.hash = view === 'job' ? `/jobs/${id}` : `/${view}`;
    setMobile(false);
  };
  const chooseProject = (id: string) => {
    if (dirty.current && !confirm('저장하지 않은 입력이 있습니다. 프로젝트를 바꿀까요?')) return;
    dirty.current = false;
    setProject(id);
    sessionStorage.setItem('designcraft-project', id);
    setLimits(initialLimits);
    setData(initial());
    setPolicy(null);
    setJob(null);
    navigate('desk');
  };

  useEffect(() => {
    const c = new AbortController();
    setConnecting(true);
    setConnected(false);
    Promise.all([
      api.get<Capabilities>('/api/capabilities', c.signal),
      api.get<Collection<Project>>('/api/projects?limit=100', c.signal),
    ])
      .then(([capabilities, response]) => {
        setCaps(capabilities);
        setProjects(response.items);
        setConnected(true);
        setNotice(null);
        if (!response.items.some((p) => p.id === projectRef.current)) {
          const id = response.items[0]?.id || '';
          setProject(id);
          sessionStorage.setItem('designcraft-project', id);
        }
      })
      .catch((e) => {
        if (!c.signal.aborted) {
          setCaps(null);
          setNotice({ tone: 'error', message: e.message });
        }
      })
      .finally(() => {
        if (!c.signal.aborted) setConnecting(false);
      });
    return () => c.abort();
  }, [api]);

  const refresh = useCallback(
    async (signal?: AbortSignal, showLoading = false) => {
      if (!connected || !project) return;
      const requestProject = project;
      const order = ++sequence.current;
      if (showLoading) setLoading(true);
      async function collection<T>(kind: Kind): Promise<Collection<T>> {
        const items: T[] = [];
        let total = 0;
        do {
          const page = await api.get<Collection<T>>(
            `/api/projects/${requestProject}/resources?kind=${kind}&limit=${Math.min(100, limits[kind] - items.length)}&offset=${items.length}`,
            signal,
          );
          total = page.total;
          items.push(...page.items);
          if (!page.items.length) break;
        } while (items.length < Math.min(limits[kind], total));
        return { items, total, limit: limits[kind], offset: 0 };
      }
      try {
        const [article, asset, template, jobs, analysis, currentPolicy, projectList, currentJob] =
          await Promise.all([
            collection<Article>('article'),
            collection<Asset>('asset'),
            collection<Template>('template'),
            collection<Job>('edit-job'),
            collection<Analysis>('analysis'),
            api.get<Policy>(`/api/projects/${requestProject}/policy`, signal),
            api.get<Collection<Project>>('/api/projects?limit=100', signal),
            route.view === 'job' && route.id
              ? api.get<Job>(`/api/edit-jobs/${encodeURIComponent(route.id)}`, signal)
              : Promise.resolve(null),
          ]);
        if (requestProject !== projectRef.current || order !== sequence.current || signal?.aborted)
          return;
        setData({ article, asset, template, 'edit-job': jobs, analysis });
        setPolicy(currentPolicy);
        setProjects(projectList.items);
        if (currentJob) setJob(currentJob);
        return true;
      } catch (e) {
        if (!signal?.aborted && requestProject === projectRef.current) {
          setNotice({ tone: 'error', message: (e as Error).message });
          if (!(e instanceof ApiError) || e.status === 401 || e.status >= 500) {
            setConnected(false);
            setCaps(null);
          }
        }
        return false;
      } finally {
        if (order === sequence.current) setLoading(false);
      }
    },
    [api, connected, project, limits, route.view, route.id],
  );
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  useEffect(() => {
    setData(initial());
    setPolicy(null);
    setJob(null);
  }, [project]);
  useEffect(() => {
    const c = new AbortController();
    void refresh(c.signal, true);
    const timer = setInterval(() => {
      if (!document.hidden && !busyRef.current) void refresh(c.signal);
    }, 5000);
    return () => {
      c.abort();
      clearInterval(timer);
    };
  }, [refresh]);
  useEffect(() => {
    if (!connected || route.view !== 'job' || !route.id) return;
    const c = new AbortController();
    api
      .get<Job>(`/api/edit-jobs/${encodeURIComponent(route.id)}`, c.signal)
      .then((value) => {
        if (c.signal.aborted) return;
        setJob(value);
        if (value.project_id !== projectRef.current) {
          setProject(value.project_id);
          sessionStorage.setItem('designcraft-project', value.project_id);
        }
      })
      .catch((e) => {
        if (!c.signal.aborted) setNotice({ tone: 'error', message: e.message });
      });
    return () => c.abort();
  }, [route.view, route.id, connected, api]);
  const run: Run = useCallback(async (task, success) => {
    if (!connectedRef.current) {
      setNotice({ tone: 'error', message: '백엔드 연결을 먼저 확인해주세요.' });
      return false;
    }
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    try {
      await task();
      const refreshed = await refreshRef.current();
      if (success && refreshed !== false) setNotice({ tone: 'success', message: success });
      return true;
    } catch (error) {
      setNotice({ tone: 'error', message: (error as Error).message });
      if (error instanceof ApiError && error.status === 409) await refreshRef.current();
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }, []);
  const open = (
    type:
      | 'project'
      | 'upload'
      | 'article-package'
      | 'new-job'
      | 'article'
      | 'template'
      | 'analyze'
      | 'extract',
  ) => {
    if (!connected) {
      setModal({ type: 'connection' });
      return;
    }
    if (!project && type !== 'project') {
      setModal({ type: 'project' });
      return;
    }
    setModal({ type });
  };
  const openJob = (value: Job) => {
    setJob(value);
    navigate('job', value.id);
  };
  const more = (kind: Kind) => setLimits((p) => ({ ...p, [kind]: Math.min(p[kind] + 20, 2048) }));
  const currentProject = projects.find((p) => p.id === project);
  const viewName =
    route.view === 'job'
      ? '지면 편집·검수'
      : views.find((v) => v[0] === route.view)?.[1] || '편집실';
  const common = { run, busy, close: () => setModal(null) };
  return (
    <ClientContext.Provider value={api}>
      <div className="app-shell">
        <a
          href="#main"
          className="skip-link"
          onClick={(e) => {
            e.preventDefault();
            document.getElementById('main')?.focus();
          }}
        >
          본문으로 건너뛰기
        </a>
        <button
          className={`sidebar-scrim ${mobile ? 'visible' : ''}`}
          aria-label="메뉴 닫기"
          onClick={() => setMobile(false)}
        />
        <aside id="workspace-navigation" className={`sidebar ${mobile ? 'open' : ''}`}>
          <div className="brand">
            <span className="brand-mark">
              <span />
              <span />
            </span>
            <strong>
              DesignCraft<span>신문 편집실</span>
            </strong>
          </div>
          <label className="project-label" htmlFor="project-select">
            신문 프로젝트
          </label>
          <div className="project-switch">
            <div className="project-symbol">
              <BookOpen size={18} />
            </div>
            <select
              id="project-select"
              aria-label="신문 프로젝트"
              value={project}
              onChange={(e) => chooseProject(e.target.value)}
              disabled={!connected || busy}
            >
              <option value="">프로젝트 선택</option>
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.data.name}
                </option>
              ))}
            </select>
            <button
              className="icon-button"
              aria-label="새 프로젝트"
              disabled={busy}
              onClick={() => open('project')}
            >
              <Plus size={16} />
            </button>
          </div>
          <span className="nav-label">워크스페이스</span>
          <nav aria-label="주 메뉴">
            {views.map(([key, title, Icon]) => (
              <a
                href={`#/${key}`}
                className={
                  route.view === key || (key === 'desk' && route.view === 'job') ? 'active' : ''
                }
                key={key}
                aria-current={
                  route.view === key || (key === 'desk' && route.view === 'job')
                    ? 'page'
                    : undefined
                }
                onClick={(event) => {
                  event.preventDefault();
                  if (!busy) navigate(key);
                }}
                aria-disabled={busy}
              >
                <Icon size={19} />
                <span>{title}</span>
                {key === 'articles' && data.article.total > 0 && (
                  <small>{data.article.total}</small>
                )}
              </a>
            ))}
          </nav>
          <div className="sidebar-bottom">
            <div className="local-label">
              <span className={connected ? 'connected-dot' : 'offline-dot'} />
              <div>
                <strong>
                  {connecting
                    ? '서버 확인 중'
                    : connected
                      ? '로컬 워크스페이스'
                      : '백엔드 연결 필요'}
                </strong>
                <span>{caps?.model.configured ? '편집 모델 연결됨' : '모델 연결 대기'}</span>
              </div>
            </div>
            <button className="connection-link" onClick={() => setModal({ type: 'connection' })}>
              <Settings2 size={17} />
              연결 설정
            </button>
            <div className="sidebar-foot">
              DesignCraft <span>v0.1</span>
            </div>
          </div>
        </aside>
        <div className="main-shell">
          <header className="topbar">
            <div className="breadcrumbs">
              <button
                className="icon-button mobile-menu"
                aria-label="메뉴 열기"
                aria-expanded={mobile}
                aria-controls="workspace-navigation"
                onClick={() => setMobile(true)}
              >
                <Menu size={20} />
              </button>
              <span>{currentProject?.data.name || '워크스페이스'}</span>
              <span className="breadcrumb-divider">/</span>
              <strong>{viewName}</strong>
            </div>
            <div className="topbar-actions">
              <button
                className="connection-status"
                aria-label={connected ? '서버 연결됨 · 연결 설정' : '서버 연결 확인 · 연결 설정'}
                onClick={() => setModal({ type: 'connection' })}
              >
                <span className={connected ? 'connected-dot' : 'offline-dot'} />
                {connected ? '서버 연결됨' : connecting ? '연결 확인 중' : '서버 미연결'}
              </button>
              <button
                className="icon-button"
                aria-label="새로고침"
                disabled={busy || connecting}
                onClick={() => (connected ? void refresh(undefined, true) : setRetry((n) => n + 1))}
              >
                <RefreshCw size={17} className={loading ? 'spin' : ''} />
              </button>
              <span className="avatar" aria-label="내 워크스페이스">
                편
              </span>
            </div>
          </header>
          <main id="main" tabIndex={-1}>
            <div className="content">
              {notice && (
                <div
                  className={`notice ${notice.tone}`}
                  role={notice.tone === 'error' ? 'alert' : 'status'}
                >
                  {notice.tone === 'error' ? <AlertCircle size={18} /> : <Check size={18} />}
                  <span>{notice.message}</span>
                  <button
                    className="icon-button"
                    aria-label="알림 닫기"
                    onClick={() => setNotice(null)}
                  >
                    <X size={17} />
                  </button>
                </div>
              )}
              {loading && project && !policy ? (
                <div className="loading main-loading">
                  <LoaderCircle className="spin" />
                  워크스페이스를 불러오고 있습니다.
                </div>
              ) : route.view === 'job' ? (
                job && job.id === route.id?.replaceAll('-', '') ? (
                  <JobView
                    key={job.id}
                    job={job}
                    caps={caps}
                    run={run}
                    busy={busy}
                    back={() => navigate('desk')}
                    onDirty={markDirty}
                  />
                ) : (
                  <Empty
                    title="편집 작업을 불러오고 있습니다."
                    action={
                      <button className="btn button" onClick={() => navigate('desk')}>
                        편집실로 돌아가기
                      </button>
                    }
                  >
                    연결 상태와 선택한 작업을 확인해주세요.
                  </Empty>
                )
              ) : route.view === 'articles' ? (
                <ArticlesView
                  articles={data.article}
                  create={() => open('article')}
                  importArticles={() => open('article-package')}
                  edit={(article) => setModal({ type: 'article', article })}
                  run={run}
                  more={() => more('article')}
                />
              ) : route.view === 'library' ? (
                <LibraryView
                  assets={data.asset}
                  templates={data.template}
                  analyses={data.analysis}
                  upload={() => open('upload')}
                  uploadFonts={() => setModal({ type: 'upload', initialType: 'font' })}
                  newTemplate={() => open('template')}
                  analyze={() => open('analyze')}
                  extract={() => open('extract')}
                  run={run}
                  more={more}
                  importTemplate={(analysis) =>
                    void run(async () => {
                      const asset = await api.send<Asset>(
                        `/api/projects/${project}/assets/from-analysis`,
                        { analysis_id: analysis.id, filename: 'template.idml' },
                      );
                      setData((d) => ({
                        ...d,
                        asset: { ...d.asset, items: [asset, ...d.asset.items] },
                      }));
                      setModal({ type: 'template', asset: asset.id });
                    }, '추출한 IDML을 편집 자료로 등록했습니다.')
                  }
                />
              ) : route.view === 'policy' ? (
                policy && project ? (
                  <PolicyView
                    key={project}
                    project={project}
                    policy={policy}
                    run={run}
                    busy={busy}
                    onDirty={markDirty}
                  />
                ) : (
                  <Empty
                    title="프로젝트를 먼저 선택해주세요."
                    action={
                      <button className="btn button" onClick={() => open('project')}>
                        프로젝트 만들기
                      </button>
                    }
                  >
                    신문 프로젝트별로 사용자 정책을 보존합니다.
                  </Empty>
                )
              ) : route.view === 'history' ? (
                <>
                  <div className="page-heading">
                    <div>
                      <span className="eyebrow">WORK HISTORY</span>
                      <h1>작업 기록</h1>
                      <p>성공과 실패를 포함한 편집 시도와 최종 채택 기록을 확인합니다.</p>
                    </div>
                  </div>
                  {data['edit-job'].items.length ? (
                    <div className="job-grid history-grid">
                      {data['edit-job'].items.map((j) => (
                        <JobCard key={j.id} job={j} open={() => openJob(j)} />
                      ))}
                    </div>
                  ) : (
                    <Empty title="아직 편집 작업이 없습니다.">
                      새 지면을 만들면 작업별 시도와 검수 기록이 여기에 남습니다.
                    </Empty>
                  )}
                  {data['edit-job'].items.length < data['edit-job'].total && (
                    <button className="load-more" onClick={() => more('edit-job')}>
                      작업 더 불러오기
                    </button>
                  )}
                </>
              ) : (
                <Dashboard
                  jobs={data['edit-job']}
                  articles={data.article}
                  assets={data.asset}
                  templateTotal={data.template.total}
                  newJob={() => open('new-job')}
                  newProject={() => open('project')}
                  hasProject={!!project}
                  openJob={openJob}
                  goArticles={() => navigate('articles')}
                  goLibrary={() => navigate('library')}
                  uploadSources={() => open('upload')}
                  uploadFonts={() =>
                    connected && project
                      ? setModal({ type: 'upload', initialType: 'font' })
                      : open('upload')
                  }
                  importArticles={() => open('article-package')}
                  configured={!!caps?.model.configured}
                  more={() => more('edit-job')}
                />
              )}
            </div>
            <footer className="main-footer">
              <span>DesignCraft 편집실</span>
              <span>사용자 정책 · 원본 관찰 · 작업 기록을 각각 보존합니다.</span>
            </footer>
          </main>
        </div>
        {modal?.type === 'connection' && (
          <ConnectionModal
            token={token}
            close={common.close}
            save={(value) => {
              setToken(value);
              setRetry((n) => n + 1);
            }}
          />
        )}
        {modal?.type === 'project' && (
          <ProjectModal
            {...common}
            saved={(value) => {
              setProjects((p) => [value, ...p]);
              chooseProject(value.id);
            }}
          />
        )}
        {modal?.type === 'upload' && project && (
          <UploadModal
            {...common}
            project={project}
            maxBytes={caps?.max_upload_bytes || 2 * 1024 * 1024 * 1024}
            initialType={modal.initialType}
          />
        )}
        {modal?.type === 'article-package' && project && (
          <ArticlePackageModal
            {...common}
            project={project}
            maxBytes={caps?.max_upload_bytes || 2 * 1024 * 1024 * 1024}
            done={() => {
              setModal(null);
              navigate('articles');
            }}
          />
        )}
        {modal?.type === 'article' && project && (
          <ArticleEditor
            nasConfigured={!!caps?.okinews_nas_configured}
            {...common}
            project={project}
            assets={data.asset.items}
            article={modal.article}
          />
        )}
        {modal?.type === 'template' && project && (
          <TemplateEditor
            {...common}
            project={project}
            assets={data.asset.items}
            initialAsset={modal.asset}
          />
        )}
        {(modal?.type === 'analyze' || modal?.type === 'extract') && project && (
          <AnalysisDialog
            {...common}
            project={project}
            assets={data.asset.items}
            extract={modal.type === 'extract'}
          />
        )}
        {modal?.type === 'new-job' && project && (
          <EditWizard
            {...common}
            project={project}
            articles={data.article.items}
            templates={data.template.items}
            saved={openJob}
          />
        )}
      </div>
    </ClientContext.Provider>
  );
}
