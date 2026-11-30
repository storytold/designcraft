import { useEffect, useState } from 'react';
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronLeft,
  Download,
  FileCheck2,
  FileText,
  LoaderCircle,
  Maximize2,
  Minus,
  Play,
  Plus,
  RotateCcw,
  Square,
  Upload,
  XCircle,
} from 'lucide-react';
import {
  dateLabel,
  isActive,
  reviewLabels,
  statuses,
  type Attempt,
  type Capabilities,
  type Job,
  type Run,
  type Schema,
} from './api/client';
import {
  Badge,
  DownloadFiles,
  Empty,
  Field,
  FormError,
  JsonViewer,
  useApi,
  useBlob,
} from './components';
import { WebArticlePreview } from './WebArticlePreview';

type QA = {
  source_text_preserved?: boolean;
  export_reopened?: boolean;
  overset_stories?: number[];
  missing_font_families?: string[];
  policy?: { key: string; text: string; status: string }[];
  required_review_keys?: string[];
  preflight?: {
    errors?: number;
    warnings?: number;
    issues?: { message: string; severity: string }[];
  };
};
type Identity = { issue: number; printed_page: number; section: string; publication_date: string };
export function jobIdentity(job: Job): Identity {
  return (job.data.snapshot as { request: Identity }).request;
}

export function JobView({
  job,
  caps,
  run,
  busy,
  back,
  onDirty,
}: {
  job: Job;
  caps: Capabilities | null;
  run: Run;
  busy: boolean;
  back: () => void;
  onDirty: (dirty: boolean) => void;
}) {
  const api = useApi();
  const [number, setNumber] = useState(0);
  const [mode, setMode] = useState('image');
  const [zoom, setZoom] = useState(85);
  const [page, setPage] = useState(0);
  const [json, setJson] = useState<{ title: string; path: string } | null>(null);
  const [reviewDirty, setReviewDirty] = useState(false);
  useEffect(() => {
    onDirty(reviewDirty);
    return () => onDirty(false);
  }, [reviewDirty, onDirty]);
  const attempts = job.data.attempts;
  const identity = jobIdentity(job);
  const fallback =
    job.data.accepted_attempt ||
    attempts.filter((a) => a.status === 'succeeded').at(-1)?.number ||
    attempts.at(-1)?.number ||
    0;
  const selected = attempts.find((a) => a.number === (number || fallback));
  const pngs = (selected?.files || [])
    .filter((f) => /^pdf-page-.*\.png$/.test(f.name))
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  const image = pngs[page] || pngs[0] || selected?.files.find((f) => f.name === 'layout.png');
  const pdf = selected?.files.find((f) => f.name === 'layout.pdf');
  const blob = useBlob(mode === 'image' ? image?.download_url : pdf?.download_url);
  useEffect(() => {
    setPage(0);
    setMode('image');
  }, [number, job.id]);
  const active = isActive(job.data.status);
  const accepted = job.data.status === 'accepted';
  const final = job.data.final as { download_url: string } | undefined;
  return (
    <div className="job-view">
      <div className="page-heading compact">
        <div>
          <button className="back-link" onClick={back}>
            <ChevronLeft size={16} />
            편집실
          </button>
          <h1>
            {identity.issue}호 <span className="muted">/</span> {identity.printed_page}면{' '}
            <small>{identity.section}</small>
          </h1>
          <p>
            {identity.publication_date} 발행 · {dateLabel(job.created_at)} 생성
          </p>
        </div>
        <div className="heading-actions">
          <Badge status={job.data.status} />
          {accepted && <WebArticlePreview job={job} disabled={busy} />}
          {['awaiting_plan', 'awaiting_input', 'queued', 'running'].includes(job.data.status) && (
            <button
              className="btn button"
              disabled={busy}
              onClick={() =>
                void run(() => api.send(`/api/resources/${job.id}/cancel`), '취소를 요청했습니다.')
              }
            >
              <Square size={14} />
              작업 취소
            </button>
          )}
          {accepted && final && (
            <button
              className="btn button primary"
              disabled={busy}
              onClick={() =>
                void run(() =>
                  api.download(
                    final.download_url,
                    `${identity.issue}호_${identity.printed_page}면.zip`,
                  ),
                )
              }
            >
              <Download size={16} />
              최종본 다운로드
            </button>
          )}
        </div>
      </div>
      {job.data.error && (
        <div
          role={accepted ? 'note' : 'alert'}
          className={`error-banner ${accepted ? 'historical-error' : ''}`}
        >
          <AlertCircle size={19} />
          <span>
            {accepted
              ? `이전 시도 ${attempts.at(-1)?.number}의 실행 기록 · ${job.data.error} · 최종본은 검토한 시도 ${job.data.accepted_attempt}입니다.`
              : `시도 ${attempts.at(-1)?.number || ''} 실패 · ${job.data.error}`}
          </span>
        </div>
      )}
      {job.data.status === 'awaiting_plan' && (
        <PlanPanel job={job} configured={!!caps?.model.configured} run={run} busy={busy} />
      )}
      {job.data.status === 'awaiting_input' && <Questions job={job} run={run} busy={busy} />}
      {active && (
        <div className="progress-banner">
          <LoaderCircle className="spin" size={19} />
          <div>
            <strong>
              {job.data.status === 'queued'
                ? '편집 순서를 기다리고 있습니다.'
                : job.data.status === 'cancelling'
                  ? '작업을 취소하고 있습니다.'
                  : '편집 결과와 PDF를 만들고 있습니다.'}
            </strong>
            <span>완료되면 이 화면에 결과가 표시됩니다. 실패한 시도도 기록에 남습니다.</span>
          </div>
        </div>
      )}
      <div className="review-layout">
        <section className="preview-panel">
          <div className="preview-toolbar">
            <div className="toolbar-group">
              <FileText size={17} />
              <strong>출력 지면</strong>
              {attempts.length > 0 && (
                <select
                  aria-label="검토할 시도"
                  value={selected?.number || ''}
                  onChange={(e) => {
                    if (
                      !reviewDirty ||
                      confirm('저장하지 않은 검수 내용이 있습니다. 다른 시도를 볼까요?')
                    )
                      setNumber(Number(e.target.value));
                  }}
                >
                  {attempts.map((a) => (
                    <option key={a.number} value={a.number}>
                      시도 {a.number} ·{' '}
                      {a.number === job.data.accepted_attempt ? '채택됨' : statuses[a.status]}
                    </option>
                  ))}
                </select>
              )}
            </div>
            <div className="toolbar-group">
              {pdf && (
                <button
                  className="icon-button"
                  aria-label="출력 PDF 다운로드"
                  onClick={() =>
                    void run(() =>
                      api.download(
                        pdf.download_url,
                        `${identity.issue}호_${identity.printed_page}면.pdf`,
                      ),
                    )
                  }
                >
                  <Download size={16} />
                </button>
              )}
              <button
                className={`toolbar-button ${mode === 'image' ? 'active' : ''}`}
                onClick={() => setMode('image')}
              >
                미리보기
              </button>
              <button
                className={`toolbar-button ${mode === 'pdf' ? 'active' : ''}`}
                onClick={() => setMode('pdf')}
              >
                PDF 원본
              </button>
            </div>
          </div>
          <div className="preview-canvas">
            {blob.url ? (
              mode === 'pdf' ? (
                <iframe src={`${blob.url}#toolbar=1`} title="출력 PDF" className="pdf-frame" />
              ) : (
                <div className="paper-wrap" style={{ width: `${zoom}%` }}>
                  <img
                    src={blob.url}
                    alt={`${identity.issue}호 ${identity.printed_page}면 시도 ${selected?.number}의 출력 PDF 미리보기`}
                    className="paper"
                  />
                </div>
              )
            ) : blob.error ? (
              <Empty title="미리보기를 불러오지 못했습니다.">{blob.error}</Empty>
            ) : image || pdf ? (
              <div className="loading">
                <LoaderCircle className="spin" />
                PDF 미리보기 불러오는 중
              </div>
            ) : (
              <Empty
                title={
                  selected?.status === 'failed'
                    ? '이 시도는 PDF를 만들지 못했습니다.'
                    : '편집 결과가 이곳에 표시됩니다.'
                }
              >
                {selected?.status === 'failed'
                  ? '아래 실행 기록에서 원인을 확인하거나 이전 시도를 선택하세요.'
                  : '배치 계획을 제출하면 실제 IDML 편집과 PDF 렌더링을 시작합니다.'}
              </Empty>
            )}
          </div>
          <div className="preview-footer">
            <span>출력 PDF 기준 미리보기</span>
            <div className="toolbar-group">
              {pngs.length > 1 && (
                <select
                  aria-label="PDF 페이지"
                  value={page}
                  onChange={(e) => setPage(Number(e.target.value))}
                >
                  {pngs.map((f, i) => (
                    <option key={f.name} value={i}>
                      PDF {i + 1}페이지 / {pngs.length}
                    </option>
                  ))}
                </select>
              )}
              <button
                className="icon-button"
                aria-label="축소"
                disabled={zoom <= 40}
                onClick={() => setZoom((z) => z - 10)}
              >
                <Minus size={15} />
              </button>
              <span>{zoom}%</span>
              <button
                className="icon-button"
                aria-label="확대"
                disabled={zoom >= 180}
                onClick={() => setZoom((z) => z + 10)}
              >
                <Plus size={15} />
              </button>
              <button
                className="icon-button"
                aria-label="미리보기 크기 맞추기"
                onClick={() => setZoom(85)}
              >
                <Maximize2 size={15} />
              </button>
            </div>
          </div>
          {selected && (
            <details className="attempt-records">
              <summary>
                시도 {selected.number} 실행 기록과 파일 {selected.files.length}개
              </summary>
              {selected.error && <p className="error-text">{selected.error}</p>}
              <DownloadFiles files={selected.files} run={run} />
              {selected.files
                .filter((f) =>
                  ['analysis.json', 'structure.json', 'execution.json'].includes(f.name),
                )
                .map((f) => (
                  <button
                    key={f.name}
                    className="text-button"
                    onClick={() => setJson({ title: f.name, path: f.download_url })}
                  >
                    {f.name} 살펴보기
                  </button>
                ))}
            </details>
          )}
        </section>
        <aside className="review-sidebar">
          <div className="panel-title">
            <FileCheck2 size={18} />
            <h2>지면 검수</h2>
            {selected && <span>시도 {selected.number}</span>}
          </div>
          {selected?.status === 'succeeded' ? (
            <Review
              key={`${job.id}-${selected.number}-${selected.review?.expected_version || 0}`}
              job={job}
              attempt={selected}
              run={run}
              busy={busy}
              active={active}
              onDirty={setReviewDirty}
            />
          ) : (
            <div className="review-waiting">
              <FileCheck2 size={32} />
              <h3>출력 후 검수할 수 있어요</h3>
              <p>기술 검사와 실제 PDF 검토를 함께 확인합니다.</p>
            </div>
          )}
        </aside>
      </div>
      {!accepted && attempts.length > 0 && !active && (
        <Revision job={job} selected={selected} run={run} busy={busy} />
      )}
      {json && <JsonViewer {...json} close={() => setJson(null)} />}
    </div>
  );
}

function PlanPanel({
  job,
  configured,
  run,
  busy,
}: {
  job: Job;
  configured: boolean;
  run: Run;
  busy: boolean;
}) {
  const api = useApi();
  const [plan, setPlan] = useState('');
  const [error, setError] = useState('');
  const [show, setShow] = useState(false);
  const previous = job.data.attempts.at(-1)?.plan;
  return (
    <section className="plan-panel">
      <div className="plan-intro">
        <span className="plan-icon">
          <Play size={20} />
        </span>
        <div>
          <h2>
            {configured ? '자동 편집을 시작할 준비가 됐습니다.' : '배치 계획을 기다리고 있습니다.'}
          </h2>
          <p>
            {configured
              ? '연결된 모델이 원고와 이번 작업의 정책을 바탕으로 배치 계획을 작성합니다.'
              : '아직 모델이 연결되지 않았습니다. 편집 자료를 받아 외부에서 작성한 배치 계획을 제출할 수 있습니다.'}
          </p>
        </div>
      </div>
      <div className="plan-actions">
        {configured && (
          <button
            className="btn button primary"
            disabled={busy}
            onClick={() =>
              void run(
                () => api.send(`/api/edit-jobs/${job.id}/request-plan`),
                '배치 계획을 요청했습니다.',
              )
            }
          >
            <Play size={15} />
            자동 편집 시작
          </button>
        )}
        <button
          className="btn button"
          disabled={busy}
          onClick={() =>
            void run(() => api.download(`/api/edit-jobs/${job.id}/context`, 'editing-context.json'))
          }
        >
          <Download size={15} />
          편집 자료 받기
        </button>
        <button className="btn button" onClick={() => setShow((s) => !s)}>
          {show ? '계획 입력 접기' : '배치 계획 제출'}
        </button>
      </div>
      {show && (
        <form
          className="plan-editor"
          onSubmit={(e) => {
            e.preventDefault();
            setError('');
            let parsed: Record<string, unknown>;
            try {
              parsed = JSON.parse(plan);
              if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error();
            } catch {
              setError('배치 계획은 올바른 JSON 객체여야 합니다.');
              return;
            }
            void run(
              () =>
                api.send(`/api/edit-jobs/${job.id}/plan`, {
                  ...parsed,
                  expected_version: job.version,
                }),
              '배치 계획을 제출했습니다.',
            );
          }}
        >
          <div className="field-heading">
            <span>배치 계획 JSON</span>
            <div className="toolbar-group">
              {previous && (
                <button
                  className="text-button"
                  type="button"
                  onClick={() =>
                    setPlan(JSON.stringify({ ...previous, expected_version: job.version }, null, 2))
                  }
                >
                  이전 계획 가져오기
                </button>
              )}
              <label className="text-upload">
                <Upload size={14} />
                파일 불러오기
                <input
                  type="file"
                  accept=".json"
                  onChange={(e) => {
                    const f = e.target.files?.[0];
                    if (f && f.size <= 1_000_000) void f.text().then(setPlan);
                    else if (f) setError('계획 파일은 1 MB 이하로 선택해주세요.');
                  }}
                />
              </label>
            </div>
          </div>
          <textarea
            aria-label="배치 계획 JSON"
            className="code-input"
            rows={12}
            required
            value={plan}
            maxLength={1_000_000}
            onChange={(e) => setPlan(e.target.value)}
            spellCheck={false}
            placeholder="편집 자료에 포함된 Plan 스키마에 맞는 JSON을 입력하세요."
          />
          <p className="hint">
            원문은 기사 필드로 참조합니다. 임의 편집 명령·셸 명령·로컬 경로는 받지 않습니다.
          </p>
          <FormError message={error} />
          <button className="btn button primary" disabled={busy || !plan.trim()}>
            계획 제출하고 편집 실행
          </button>
        </form>
      )}
    </section>
  );
}

function Questions({ job, run, busy }: { job: Job; run: Run; busy: boolean }) {
  const api = useApi();
  const [answers, setAnswers] = useState<Record<string, string>>({});
  return (
    <form
      className="questions-panel"
      onSubmit={(e) => {
        e.preventDefault();
        void run(
          () =>
            api.send(`/api/edit-jobs/${job.id}/answers`, {
              expected_version: job.version,
              answers,
            }),
          '답변을 저장했습니다. 배치 계획을 다시 요청할 수 있습니다.',
        );
      }}
    >
      <h2>편집 전에 확인이 필요합니다.</h2>
      {job.data.pending_questions?.map((q) => (
        <Field key={q.id} label={q.prompt}>
          <input
            required
            list={`answers-${q.id}`}
            maxLength={4096}
            value={answers[q.id] || ''}
            onChange={(e) => setAnswers((a) => ({ ...a, [q.id]: e.target.value }))}
          />
          <datalist id={`answers-${q.id}`}>
            {q.options?.map((o) => (
              <option key={o} value={o} />
            ))}
          </datalist>
        </Field>
      ))}
      <button className="btn button primary" disabled={busy}>
        답변 저장
      </button>
    </form>
  );
}

function Review({
  job,
  attempt,
  run,
  busy,
  active,
  onDirty,
}: {
  job: Job;
  attempt: Attempt;
  run: Run;
  busy: boolean;
  active: boolean;
  onDirty: (dirty: boolean) => void;
}) {
  const api = useApi();
  const qa = (attempt.qa || {}) as QA;
  const saved = attempt.review;
  const accepted = job.data.status === 'accepted';
  const keys = [
    ...new Set([...(qa.required_review_keys || []), ...(qa.policy || []).map((p) => p.key)]),
  ];
  const [items, setItems] = useState<Record<string, Schema['ReviewItem']>>(() =>
    Object.fromEntries(
      keys.map((key) => [
        key,
        saved?.items.find((i) => i.key === key) || { key, verdict: 'unmeasured', evidence: '' },
      ]),
    ),
  );
  const [visual, setVisual] = useState(saved?.pdf_visually_reviewed || false);
  const [notes, setNotes] = useState(saved?.notes || '');
  const [ack, setAck] = useState(false);
  const [reason, setReason] = useState('');
  const changed =
    !accepted &&
    (saved
      ? visual !== saved.pdf_visually_reviewed ||
        notes !== (saved.notes || '') ||
        Object.values(items).some((item) => {
          const stored = saved.items.find((v) => v.key === item.key);
          return !stored || stored.evidence !== item.evidence || stored.verdict !== item.verdict;
        })
      : visual ||
        !!notes ||
        Object.values(items).some((item) => item.evidence || item.verdict !== 'unmeasured'));
  useEffect(() => {
    onDirty(changed);
    return () => onDirty(false);
  }, [changed, onDirty]);
  const issues =
    !!qa.overset_stories?.length ||
    !!qa.missing_font_families?.length ||
    !!qa.preflight?.issues?.length ||
    saved?.items.some((i) => i.verdict !== 'pass');
  return (
    <div className="review-content">
      <div className="technical-title">
        기술 검사 <span>자동 측정</span>
      </div>
      <div className="technical-grid">
        <div>
          <span>글 넘침</span>
          <strong className={qa.overset_stories?.length ? 'warning-text' : 'success-text'}>
            {qa.overset_stories?.length ?? '—'}
            <small>건</small>
          </strong>
        </div>
        <div>
          <span>원문 보존</span>
          <strong className={qa.source_text_preserved ? 'success-text' : 'warning-text'}>
            {qa.source_text_preserved ? '확인' : '미확인'}
          </strong>
        </div>
        <div>
          <span>폰트 누락</span>
          <strong className={qa.missing_font_families?.length ? 'warning-text' : 'success-text'}>
            {qa.missing_font_families?.length ?? '—'}
            <small>종</small>
          </strong>
        </div>
        <div>
          <span>기술 경고</span>
          <strong className={qa.preflight?.warnings ? 'warning-text' : ''}>
            {qa.preflight?.warnings ?? 0}
            <small>건</small>
          </strong>
        </div>
      </div>
      {!!qa.preflight?.issues?.length && (
        <details className="diagnostics">
          <summary>기술 진단 {qa.preflight.issues.length}건 보기</summary>
          {qa.preflight.issues.map((issue, i) => (
            <p key={i}>
              <AlertCircle size={14} />
              {issue.message}
            </p>
          ))}
        </details>
      )}
      <div className="review-note">
        <AlertCircle size={16} />
        <span>넘침 0건만으로 편집 품질을 판단하지 않습니다. 출력 PDF를 직접 확인하세요.</span>
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run(
            () =>
              api.send(
                `/api/edit-jobs/${job.id}/attempts/${attempt.number}/review`,
                {
                  expected_version: job.version,
                  pdf_visually_reviewed: visual,
                  items: Object.values(items),
                  notes,
                },
                'PUT',
              ),
            '검수 기록을 저장했습니다.',
          );
        }}
      >
        <div className="technical-title">
          편집 품질 검토 <span>직접 기록</span>
        </div>
        <div className="review-items">
          {keys.map((key) => (
            <details className="review-item" key={key}>
              <summary>
                <span>
                  {items[key].verdict === 'pass' ? (
                    <CheckCircle2 size={16} className="success-text" />
                  ) : items[key].verdict === 'issue' ? (
                    <XCircle size={16} className="warning-text" />
                  ) : (
                    <span className="unchecked-circle" />
                  )}
                  {qa.policy?.find((p) => p.key === key)?.text || reviewLabels[key] || key}
                </span>
                <small>
                  {items[key].verdict === 'pass'
                    ? '확인'
                    : items[key].verdict === 'issue'
                      ? '문제 있음'
                      : '미측정'}
                </small>
              </summary>
              <div className="review-item-input">
                <select
                  aria-label={`${qa.policy?.find((p) => p.key === key)?.text || reviewLabels[key] || key} 검수 판정`}
                  disabled={accepted}
                  value={items[key].verdict}
                  onChange={(e) =>
                    setItems((prev) => ({
                      ...prev,
                      [key]: {
                        ...prev[key],
                        verdict: e.target.value as Schema['ReviewItem']['verdict'],
                      },
                    }))
                  }
                >
                  <option value="unmeasured">미측정 / 추가 검토</option>
                  <option value="pass">확인</option>
                  <option value="issue">문제 있음</option>
                </select>
                <textarea
                  aria-label={`${qa.policy?.find((p) => p.key === key)?.text || reviewLabels[key] || key} 검수 근거`}
                  disabled={accepted}
                  rows={2}
                  maxLength={8192}
                  placeholder="실제로 확인한 내용과 근거를 기록하세요."
                  value={items[key].evidence}
                  onChange={(e) =>
                    setItems((prev) => ({
                      ...prev,
                      [key]: { ...prev[key], evidence: e.target.value },
                    }))
                  }
                />
              </div>
            </details>
          ))}
        </div>
        <Field label="검수 메모">
          <textarea
            rows={2}
            maxLength={4096}
            disabled={accepted}
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
          />
        </Field>
        <label className="check-line visual-confirm">
          <input
            type="checkbox"
            disabled={accepted}
            checked={visual}
            onChange={(e) => setVisual(e.target.checked)}
          />
          출력 PDF의 모든 페이지를 직접 확인했습니다.
        </label>
        {!accepted && (
          <button
            className="btn button full"
            disabled={busy || Object.values(items).some((i) => !i.evidence.trim())}
          >
            검수 기록 저장
          </button>
        )}
      </form>
      {!accepted && (
        <div className="accept-panel">
          <h3>검토한 결과 채택</h3>
          <p>선택한 시도 {attempt.number}의 IDML·PDF·PNG를 최종본으로 저장합니다.</p>
          {issues && (
            <>
              <label className="check-line">
                <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} />
                남은 문제·미측정·기술 경고를 확인했습니다.
              </label>
              <textarea
                aria-label="남은 문제를 포함해 채택하는 이유"
                rows={2}
                value={reason}
                maxLength={4096}
                onChange={(e) => setReason(e.target.value)}
                placeholder="이 결과를 채택하는 이유"
              />
            </>
          )}
          <button
            className="btn button primary full"
            disabled={
              busy ||
              active ||
              changed ||
              !saved?.pdf_visually_reviewed ||
              (!!issues && (!ack || !reason.trim()))
            }
            onClick={() =>
              void run(
                () =>
                  api.send(`/api/edit-jobs/${job.id}/accept`, {
                    expected_version: job.version,
                    attempt: attempt.number,
                    acknowledge_remaining_issues: ack,
                    reason,
                  }),
                '검토한 결과를 최종본으로 채택했습니다.',
              )
            }
          >
            <Check size={16} />이 시도 최종 채택
          </button>
          {(changed || !saved?.pdf_visually_reviewed) && (
            <small>PDF 확인과 검수 기록 저장이 먼저 필요합니다.</small>
          )}
        </div>
      )}
      {accepted && (
        <div className="accepted-note">
          <CheckCircle2 size={20} />
          {job.data.accepted_attempt === attempt.number
            ? '검토를 거쳐 최종 채택된 결과입니다.'
            : '이전 편집 시도의 기록입니다. 채택한 결과는 시도 선택에서 확인하세요.'}
        </div>
      )}
    </div>
  );
}

function Revision({
  job,
  selected,
  run,
  busy,
}: {
  job: Job;
  selected?: Attempt;
  run: Run;
  busy: boolean;
}) {
  const api = useApi();
  const [request, setRequest] = useState('');
  const [base, setBase] = useState(
    String(
      selected?.status === 'succeeded'
        ? selected.number
        : job.data.attempts.filter((a) => a.status === 'succeeded').at(-1)?.number || '',
    ),
  );
  return (
    <form
      className="revision-panel"
      onSubmit={(e) => {
        e.preventDefault();
        void run(
          () =>
            api.send(`/api/edit-jobs/${job.id}/revisions`, {
              expected_version: job.version,
              base_attempt: base ? Number(base) : null,
              request,
            }),
          '수정 요청을 저장했습니다. 새 배치 계획을 제출해주세요.',
        );
      }}
    >
      <div>
        <RotateCcw size={20} />
        <h2>수정 요청</h2>
        <span>{job.data.attempts.length} / 5회 시도</span>
      </div>
      <p>이전 결과를 기준으로 수정 사항을 누적합니다. 실패한 시도도 횟수에 포함됩니다.</p>
      <div className="revision-fields">
        <Field label="수정 기준">
          <select value={base} onChange={(e) => setBase(e.target.value)}>
            <option value="">최초 템플릿에서 다시 시작</option>
            {job.data.attempts
              .filter((a) => a.status === 'succeeded')
              .map((a) => (
                <option key={a.number} value={a.number}>
                  시도 {a.number}의 편집 결과
                </option>
              ))}
          </select>
        </Field>
        <Field label="변경할 내용">
          <textarea
            required
            maxLength={16_000}
            rows={2}
            value={request}
            onChange={(e) => setRequest(e.target.value)}
            placeholder="어떤 부분을 어떻게 수정할지 입력하세요."
          />
        </Field>
        <button
          className="btn button"
          disabled={busy || job.data.attempts.length >= 5 || !request.trim()}
        >
          수정 요청 저장
        </button>
      </div>
      {job.data.attempts.length >= 5 && (
        <p className="warning-text">
          최대 5회 시도를 사용했습니다. 이전 검토 결과 중 채택할 시도를 선택해주세요.
        </p>
      )}
    </form>
  );
}
