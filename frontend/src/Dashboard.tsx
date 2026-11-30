import {
  ArrowRight,
  Check,
  ChevronRight,
  FileText,
  FolderOpen,
  Image,
  Layers3,
  Plus,
  Upload,
} from 'lucide-react';
import { useState } from 'react';
import type { Article, Asset, Collection, Job } from './api/client';
import { JobCard } from './views';

type Props = {
  jobs: Collection<Job>;
  articles: Collection<Article>;
  assets: Collection<Asset>;
  templateTotal: number;
  newJob: () => void;
  newProject: () => void;
  hasProject: boolean;
  openJob: (job: Job) => void;
  goArticles: () => void;
  goLibrary: () => void;
  uploadSources: () => void;
  uploadFonts: () => void;
  importArticles: () => void;
  configured: boolean;
  more: () => void;
};

export function Dashboard({
  jobs,
  articles,
  assets,
  templateTotal,
  newJob,
  newProject,
  hasProject,
  openJob,
  goArticles,
  goLibrary,
  uploadSources,
  uploadFonts,
  importArticles,
  configured,
  more,
}: Props) {
  const [filter, setFilter] = useState('all');
  const working = jobs.items.filter((j) =>
    ['awaiting_plan', 'awaiting_input', 'queued', 'running'].includes(j.data.status),
  ).length;
  const waiting = jobs.items.filter((j) => j.data.status === 'succeeded').length;
  const shown = jobs.items.filter(
    (j) =>
      filter === 'all' ||
      (filter === 'review'
        ? j.data.status === 'succeeded'
        : ['awaiting_plan', 'awaiting_input', 'queued', 'running'].includes(j.data.status)),
  );
  const hasFonts = assets.items.some((a) => a.data.type === 'font');
  const hasSources = assets.items.some((a) => ['source', 'template'].includes(a.data.type));
  const recent = articles.items.slice(0, 4);
  return (
    <div className="editorial-desk">
      <div className="page-heading desk-heading">
        <div>
          <span className="eyebrow">신문 편집 워크스페이스</span>
          <h1>지면 편집실</h1>
          <p>이번 호의 원고를 준비하고, 편집한 지면을 확인하세요.</p>
        </div>
        <div className="heading-actions">
          {hasProject && (
            <button className="button btn" onClick={newJob}>
              <Plus size={17} />새 지면 만들기
            </button>
          )}
          <button
            className="button primary btn btn--primary"
            onClick={hasProject ? importArticles : newProject}
          >
            {hasProject ? <Upload size={17} /> : <Plus size={17} />}
            {hasProject ? '기사·사진 ZIP 가져오기' : '신문 프로젝트 만들기'}
          </button>
        </div>
      </div>

      <ol className="desk-stages" aria-label="지면 제작 순서">
        {['공통 자료 준비', '원고·사진 가져오기', '지면 편집·PDF 검수'].map((label, index) => (
          <li key={label}>
            <span>{String(index + 1).padStart(2, '0')}</span>
            {label}
            {index < 2 && <ChevronRight size={15} aria-hidden="true" />}
          </li>
        ))}
      </ol>

      <div className="desk-columns">
        <div className="desk-main">
          <section className="manuscript-panel" aria-labelledby="manuscript-title">
            <div className="desk-panel-heading">
              <div>
                <span className="section-kicker">이번 호 준비</span>
                <h2 id="manuscript-title">
                  원고와 사진{' '}
                  <data className="count" value={articles.total}>
                    {articles.total}
                  </data>
                </h2>
              </div>
              {articles.total > 0 && (
                <button className="text-button" onClick={goArticles}>
                  원고 보관함 열기 <ArrowRight size={15} />
                </button>
              )}
            </div>
            {recent.length ? (
              <>
                <div className="desk-article-list">
                  {recent.map((article, index) => (
                    <button key={article.id} className="desk-article-row" onClick={goArticles}>
                      <span className="article-index">{String(index + 1).padStart(2, '0')}</span>
                      <span className="desk-article-copy">
                        <strong>{article.data.title}</strong>
                        <span>
                          {article.data.reporter || '기자명 미입력'}
                          <i />
                          {article.data.body.length.toLocaleString()}자
                        </span>
                      </span>
                      <span className="desk-photo-count">
                        <Image size={15} />
                        {article.data.photos?.length || 0}
                        <span className="sr-only">장 사진</span>
                      </span>
                      <ChevronRight size={16} />
                    </button>
                  ))}
                </div>
                <div className="manuscript-foot">
                  <span>가져온 원고의 제목·사진 연결·캡션을 확인해주세요.</span>
                  <button className="text-button" onClick={goArticles}>
                    원고 확인하기 <ArrowRight size={15} />
                  </button>
                </div>
              </>
            ) : (
              <div className="manuscript-empty">
                <div className="document-symbol" aria-hidden="true">
                  <FileText size={34} strokeWidth={1.3} />
                </div>
                <h3>
                  {hasProject ? '기사 폴더를 한 번에 가져오세요' : '첫 신문 프로젝트를 준비하세요'}
                </h3>
                <p>
                  {hasProject
                    ? '원고와 사진이 담긴 폴더를 ZIP으로 올리면 기사별로 모아줍니다.'
                    : '신문별로 공통 자료와 원고, 지면 편집 기록을 함께 보관합니다.'}
                </p>
                <button className="button btn" onClick={hasProject ? importArticles : newProject}>
                  {hasProject ? <Upload size={16} /> : <Plus size={16} />}
                  {hasProject ? 'ZIP 파일 선택하기' : '신문 프로젝트 만들기'}
                </button>
                <div className="format-list" aria-label="지원하는 원고 형식">
                  {['TXT', 'DOCX', 'HWP', 'HWPX'].map((format) => (
                    <span key={format}>{format}</span>
                  ))}
                  <span className="format-note">JPG·PNG 사진</span>
                </div>
              </div>
            )}
          </section>

          <section className="desk-jobs" aria-labelledby="jobs-title">
            <div className="section-heading">
              <h2 id="jobs-title">
                편집 작업 <data value={jobs.total}>{jobs.total}</data>
              </h2>
              <div className="segmented" aria-label="작업 상태 필터">
                {[
                  ['all', '전체'],
                  ['working', `진행 중 ${working}`],
                  ['review', `검수 대기 ${waiting}`],
                ].map(([key, label]) => (
                  <button
                    key={key}
                    className={filter === key ? 'active' : ''}
                    aria-pressed={filter === key}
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
              <div className="desk-jobs-empty">
                <Layers3 size={24} strokeWidth={1.4} />
                <div>
                  <h3>
                    {filter === 'all' ? '아직 편집 작업이 없습니다' : '해당 상태의 작업이 없습니다'}
                  </h3>
                  <p>
                    {filter === 'all'
                      ? '원고와 템플릿을 준비한 뒤 새 지면을 만들 수 있습니다.'
                      : '다른 상태의 작업을 확인해보세요.'}
                  </p>
                </div>
                {hasProject && filter === 'all' && (
                  <button className="text-button" onClick={newJob}>
                    지면 만들기 <ArrowRight size={15} />
                  </button>
                )}
              </div>
            )}
            {(working > 0 || waiting > 0) && (
              <p className="loaded-note">상태별 개수는 불러온 작업 기준입니다.</p>
            )}
            {jobs.items.length < jobs.total && (
              <button className="load-more" onClick={more}>
                작업 더 불러오기 ({jobs.items.length}/{jobs.total})
              </button>
            )}
          </section>
        </div>

        <aside className="desk-preparation" aria-labelledby="preparation-title">
          <div className="preparation-heading">
            <span className="section-kicker">처음 한 번 준비</span>
            <h2 id="preparation-title">공통 자료</h2>
            <p>이 신문에서 계속 사용할 자료입니다.</p>
          </div>
          <div className="preparation-list">
            <button onClick={uploadFonts} className="preparation-row">
              <span className="preparation-symbol" aria-hidden="true">
                Aa
              </span>
              <span>
                <strong>공통 폰트</strong>
                <small>TTF·OTF 파일 또는 폰트 ZIP</small>
              </span>
              {hasFonts ? (
                <Check className="success-text" size={17} aria-label="등록된 폰트 있음" />
              ) : (
                <Plus size={17} />
              )}
            </button>
            <button onClick={uploadSources} className="preparation-row">
              <span className="preparation-symbol">
                <FolderOpen size={20} />
              </span>
              <span>
                <strong>기존 신문 지면</strong>
                <small>IDML 파일 또는 패키지 ZIP</small>
              </span>
              {hasSources ? (
                <Check className="success-text" size={17} aria-label="등록된 원본 있음" />
              ) : (
                <Plus size={17} />
              )}
            </button>
            <button onClick={goLibrary} className="preparation-row">
              <span className="preparation-symbol">
                <Layers3 size={20} />
              </span>
              <span>
                <strong>편집 템플릿</strong>
                <small>
                  {templateTotal
                    ? `${templateTotal}개 템플릿 등록됨`
                    : '원본 지면에서 추출하거나 등록'}
                </small>
              </span>
              <ChevronRight size={17} />
            </button>
          </div>
          <button className="text-button preparation-library" onClick={goLibrary}>
            자료·템플릿 관리 <ArrowRight size={15} />
          </button>
          <div className="desk-model-status">
            <span className={configured ? 'connected-dot' : 'offline-dot'} />
            <div>
              <strong>{configured ? '편집 모델 연결됨' : '편집 모델 미연결'}</strong>
              <p>
                {configured
                  ? '지면 작업에서 자동 편집을 요청할 수 있습니다.'
                  : '원고 준비와 배치 계획 제출을 사용할 수 있습니다.'}
              </p>
            </div>
          </div>
        </aside>
      </div>
    </div>
  );
}
