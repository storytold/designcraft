import { useState, type FormEvent } from 'react';
import { Check, Image, Plus, Trash2, Upload, FileText, CheckCircle2 } from 'lucide-react';
import {
  assetTypes,
  canonical,
  type Article,
  type Asset,
  type Job,
  type Project,
  type Run,
  type Schema,
  type Template,
} from './api/client';
import { AssetImage, Field, FormError, Modal, useApi } from './components';

type Common = { close: () => void; run: Run; busy: boolean };
export function ConnectionModal({
  token,
  save,
  close,
}: {
  token: string;
  save: (token: string) => void;
  close: () => void;
}) {
  const [value, setValue] = useState(token);
  return (
    <Modal title="백엔드 연결" description="로컬 편집 서버에 연결합니다." close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          save(value.trim());
          close();
        }}
      >
        <div className="info-box">
          API는 개발 서버를 통해 연결됩니다. 인증 토큰은 현재 화면의 메모리에만 보관합니다.
        </div>
        <Field label="Bearer 토큰" hint="서버에 인증이 설정되지 않았다면 비워두세요.">
          <input
            type="password"
            autoComplete="off"
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
        </Field>
        <div className="modal-actions">
          <button type="button" className="button" onClick={close}>
            취소
          </button>
          <button className="button primary">연결 확인</button>
        </div>
      </form>
    </Modal>
  );
}

export function ProjectModal({
  close,
  run,
  busy,
  saved,
}: Common & { saved: (project: Project) => void }) {
  const api = useApi();
  const [name, setName] = useState('');
  return (
    <Modal
      title="신문 프로젝트 만들기"
      description="한 신문의 자료와 편집 작업을 함께 관리합니다."
      close={close}
      dirty={!!name}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run(async () => {
            saved(await api.send<Project>('/api/projects', { name: name.trim() }));
            close();
          }, '프로젝트를 만들었습니다.');
        }}
      >
        <Field label="신문 이름">
          <input
            autoFocus
            required
            maxLength={256}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="신문 또는 발행처 이름"
          />
        </Field>
        <div className="modal-actions">
          <button className="button" type="button" onClick={close}>
            취소
          </button>
          <button className="button primary" disabled={busy || !name.trim()}>
            프로젝트 만들기
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function UploadModal({
  project,
  close,
  run,
  busy,
  maxBytes,
}: Common & { project: string; maxBytes: number }) {
  const api = useApi();
  const [type, setType] = useState('source');
  const [files, setFiles] = useState<File[]>([]);
  const [progress, setProgress] = useState('');
  const [error, setError] = useState('');
  const accept: Record<string, string> = {
    source: '.idml,.zip',
    template: '.idml,.zip',
    photo: '.png,.jpg,.jpeg',
    reference: '.pdf',
    font: '.otf,.ttf',
  };
  return (
    <Modal
      title="자료 업로드"
      description="원본을 보존하고 프로젝트의 편집 자료로 등록합니다."
      close={close}
      dirty={files.length > 0}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setError('');
          if (files.length > 32 || files.some((f) => f.size > maxBytes)) {
            setError(
              `한 번에 32개까지, 파일당 ${Math.round(maxBytes / 1024 / 1024)} MB까지 올릴 수 있습니다.`,
            );
            return;
          }
          void run(async () => {
            for (const [i, file] of files.entries()) {
              setProgress(`${i + 1} / ${files.length} · ${file.name}`);
              await api.upload(project, type, file);
              setFiles((left) => left.filter((f) => f !== file));
            }
            close();
          }, '자료를 등록했습니다.');
        }}
      >
        <Field label="자료 종류">
          <select
            value={type}
            onChange={(e) => {
              setType(e.target.value);
              setFiles([]);
            }}
          >
            {Object.entries(assetTypes).map(([key, name]) => (
              <option key={key} value={key}>
                {name}
              </option>
            ))}
          </select>
        </Field>
        <label className="drop-zone">
          <Upload size={28} />
          <strong>파일을 선택해 업로드</strong>
          <span>
            {accept[type].replaceAll(',', ' · ')} · 파일당 최대 {Math.round(maxBytes / 1024 / 1024)}{' '}
            MB
          </span>
          <input
            key={type}
            type="file"
            multiple
            accept={accept[type]}
            required
            onChange={(e) => setFiles(Array.from(e.target.files || []))}
          />
        </label>
        {type === 'source' && (
          <p className="hint">
            사진·폰트 연결이 있다면 IDML 한 개와 Links/, Document Fonts/를 포함한 ZIP을 올리세요.
          </p>
        )}
        {files.length > 0 && (
          <div className="selected-files">
            {files.map((f, i) => (
              <span key={i}>
                <FileText size={14} />
                {f.name}
              </span>
            ))}
          </div>
        )}
        <FormError message={error} />
        {progress && busy && (
          <p role="status" className="hint">
            {progress}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" className="button" onClick={close} disabled={busy}>
            취소
          </button>
          <button className="button primary" disabled={busy || !files.length}>
            {busy ? '업로드 중…' : `${files.length || ''}개 파일 등록`}
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function ArticleEditor({
  project,
  assets,
  article,
  close,
  run,
  busy,
}: Common & { project: string; assets: Asset[]; article?: Article }) {
  const api = useApi();
  const [value, setValue] = useState<Schema['ArticleInput']>(
    article?.data || {
      title: '',
      subtitle: '',
      body: '',
      reporter: '',
      importance: null,
      photos: [],
      instructions: '',
    },
  );
  const [extraPhotos, setExtraPhotos] = useState<Asset[]>([]);
  const [dirty, setDirty] = useState(false);
  const [error, setError] = useState('');
  const update = (data: Partial<Schema['ArticleInput']>) => {
    setDirty(true);
    setValue((prev) => ({ ...prev, ...data }));
  };
  const photos = [...assets, ...extraPhotos].filter(
    (a, i, all) => a.data.type === 'photo' && all.findIndex((b) => b.id === a.id) === i,
  );
  const selected = value.photos || [];
  async function importText(file?: File) {
    if (!file) return;
    if (file.size > 800_000) {
      setError('원고는 200,000자까지 입력할 수 있습니다.');
      return;
    }
    const text = await file.text();
    if (text.length > 200_000) {
      setError('원고는 200,000자까지 입력할 수 있습니다.');
      return;
    }
    update({ body: text });
  }
  return (
    <Modal
      title={article ? '원고 수정' : '새 원고 등록'}
      description="기사 원문과 관련 사진·캡션을 함께 보관합니다."
      close={close}
      wide
      dirty={dirty}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void run(async () => {
            await api.send(
              article ? `/api/articles/${article.id}` : `/api/projects/${project}/articles`,
              article ? { ...value, expected_version: article.version } : value,
              article ? 'PUT' : 'POST',
            );
            close();
          }, '원고를 저장했습니다.');
        }}
      >
        <div className="form-grid">
          <Field label="제목" wide>
            <input
              autoFocus
              required
              maxLength={4096}
              value={value.title}
              onChange={(e) => update({ title: e.target.value })}
              placeholder="기사 제목을 입력하세요"
            />
          </Field>
          <Field label="부제" wide>
            <input
              maxLength={4096}
              value={value.subtitle || ''}
              onChange={(e) => update({ subtitle: e.target.value })}
            />
          </Field>
          <Field label="기자명">
            <input
              maxLength={4096}
              value={value.reporter || ''}
              onChange={(e) => update({ reporter: e.target.value })}
            />
          </Field>
          <Field label="편집 중요도">
            <select
              value={value.importance || ''}
              onChange={(e) =>
                update({
                  importance: (e.target.value as Schema['ArticleInput']['importance']) || null,
                })
              }
            >
              <option value="">지정하지 않음</option>
              <option value="lead">주기사</option>
              <option value="normal">일반 기사</option>
              <option value="brief">짧은 기사</option>
            </select>
          </Field>
        </div>
        <div className="field-heading">
          <span>본문</span>
          <label className="text-upload">
            TXT 불러오기
            <input
              type="file"
              accept=".txt"
              onChange={(e) => void importText(e.target.files?.[0])}
            />
          </label>
        </div>
        <textarea
          className="body-editor"
          aria-label="본문"
          required
          maxLength={200_000}
          value={value.body}
          onChange={(e) => update({ body: e.target.value })}
          placeholder="기사 원문 전체를 입력하세요. 편집 과정에서 임의로 요약하지 않습니다."
        />
        <p className="character-count">{value.body.length.toLocaleString()}자</p>
        <div className="field-heading">
          <span>
            관련 사진 <small>{selected.length}개 연결</small>
          </span>
          <label className="text-upload">
            <Plus size={14} />
            사진 업로드
            <input
              type="file"
              accept=".png,.jpg,.jpeg"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file)
                  void run(async () => {
                    const asset = await api.upload(project, 'photo', file);
                    setExtraPhotos((p) => [...p, asset]);
                    update({ photos: [...selected, { asset_id: asset.id, caption: '' }] });
                  }, '사진을 업로드했습니다.');
              }}
            />
          </label>
        </div>
        <p className="hint">
          사진을 원고에 연결합니다. 실제 지면에 사용할지는 편집 작업에서 별도로 선택합니다.
        </p>
        <div className="photo-picker">
          {photos.map((photo) => {
            const attached = selected.find((p) => canonical(p.asset_id) === photo.id);
            return (
              <div key={photo.id} className={`photo-option ${attached ? 'selected' : ''}`}>
                <label>
                  <AssetImage id={photo.id} alt={photo.data.original_name} />
                  <span>
                    <input
                      type="checkbox"
                      checked={!!attached}
                      onChange={(e) =>
                        update({
                          photos: e.target.checked
                            ? [...selected, { asset_id: photo.id, caption: '' }]
                            : selected.filter((p) => canonical(p.asset_id) !== photo.id),
                        })
                      }
                    />
                    {photo.data.original_name}
                  </span>
                </label>
                {attached && (
                  <input
                    aria-label={`${photo.data.original_name} 캡션`}
                    placeholder="사진 캡션"
                    maxLength={4096}
                    value={attached.caption || ''}
                    onChange={(e) =>
                      update({
                        photos: selected.map((p) =>
                          canonical(p.asset_id) === photo.id
                            ? { ...p, caption: e.target.value }
                            : p,
                        ),
                      })
                    }
                  />
                )}
              </div>
            );
          })}
        </div>
        <Field label="이 기사에 대한 편집 지시">
          <textarea
            rows={2}
            maxLength={4096}
            value={value.instructions || ''}
            onChange={(e) => update({ instructions: e.target.value })}
          />
        </Field>
        <FormError message={error} />
        <div className="modal-actions">
          <button
            className="button"
            type="button"
            onClick={() => {
              if (!dirty || confirm('작성 중인 원고를 닫을까요?')) close();
            }}
          >
            취소
          </button>
          <button className="button primary" disabled={busy}>
            원고 저장
          </button>
        </div>
      </form>
    </Modal>
  );
}

type AdRow = { name: string; x: number; y: number; width: number; height: number; names: string };
export function TemplateEditor({
  project,
  assets,
  initialAsset,
  close,
  run,
  busy,
}: Common & { project: string; assets: Asset[]; initialAsset?: string }) {
  const api = useApi();
  const [name, setName] = useState('');
  const [asset, setAsset] = useState(initialAsset || '');
  const [guide, setGuide] = useState('');
  const [replace, setReplace] = useState('');
  const [index, setIndex] = useState(0);
  const [ads, setAds] = useState<AdRow[]>([]);
  const [error, setError] = useState('');
  return (
    <Modal
      title="템플릿 등록"
      description="실제 편집을 시작할 빈 IDML과 확인한 광고 자리를 등록합니다."
      close={close}
      wide
      dirty={!!name || !!guide || ads.length > 0}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setError('');
          if (
            ads.some((a) => !a.name.trim()) ||
            new Set(ads.map((a) => a.name.trim())).size !== ads.length
          ) {
            setError('광고 자리 이름은 비어 있거나 중복될 수 없습니다.');
            return;
          }
          void run(async () => {
            await api.send(`/api/projects/${project}/templates`, {
              name,
              asset_id: asset,
              guide,
              page_index: index,
              replaceable_names: replace
                .split('\n')
                .map((s) => s.trim())
                .filter(Boolean),
              ad_slots: Object.fromEntries(
                ads.map(({ name, x, y, width, height }) => [name.trim(), { x, y, width, height }]),
              ),
              ad_slot_names: Object.fromEntries(
                ads.map((a) => [
                  a.name.trim(),
                  a.names
                    .split('\n')
                    .map((s) => s.trim())
                    .filter(Boolean),
                ]),
              ),
            });
            close();
          }, '템플릿을 등록했습니다.');
        }}
      >
        <div className="form-grid">
          <Field label="템플릿 이름">
            <input
              required
              value={name}
              maxLength={256}
              onChange={(e) => setName(e.target.value)}
              placeholder="템플릿 이름"
            />
          </Field>
          <Field label="편집 시작 IDML">
            <select required value={asset} onChange={(e) => setAsset(e.target.value)}>
              <option value="">자료 선택</option>
              {assets
                .filter((a) => ['template', 'source'].includes(a.data.type))
                .map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.data.original_name}
                  </option>
                ))}
            </select>
          </Field>
          <Field label="내부 페이지 인덱스" hint="0부터 시작하며 실제 면 번호와 다릅니다.">
            <input
              type="number"
              min={0}
              max={999}
              required
              value={index}
              onChange={(e) => setIndex(Number(e.target.value))}
            />
          </Field>
        </div>
        <Field label="템플릿 가이드">
          <textarea
            rows={4}
            maxLength={100_000}
            value={guide}
            onChange={(e) => setGuide(e.target.value)}
          />
        </Field>
        <div className="field-heading">
          <span>
            확인한 광고 자리 <small>{ads.length}곳</small>
          </span>
          <button
            type="button"
            className="button small"
            disabled={ads.length >= 32}
            onClick={() =>
              setAds((prev) => [
                ...prev,
                { name: '', x: 0, y: 0, width: 100, height: 100, names: '' },
              ])
            }
          >
            <Plus size={14} />
            광고 자리 추가
          </button>
        </div>
        <p className="hint">
          원본에서 확인한 자리를 입력하세요. 좌표와 크기는 spread 공간의 pt 단위입니다.
        </p>
        {ads.map((ad, i) => (
          <div className="ad-row" key={i}>
            <input
              aria-label={`광고 ${i + 1} 이름`}
              placeholder="광고 자리 이름"
              required
              value={ad.name}
              onChange={(e) =>
                setAds((p) => p.map((a, n) => (n === i ? { ...a, name: e.target.value } : a)))
              }
            />
            <div className="ad-coordinates">
              {(['x', 'y', 'width', 'height'] as const).map((key) => (
                <Field key={key} label={{ x: 'X', y: 'Y', width: '너비', height: '높이' }[key]}>
                  <input
                    type="number"
                    min={['width', 'height'].includes(key) ? 0.01 : -100_000}
                    max={20_000}
                    step="any"
                    value={ad[key]}
                    onChange={(e) =>
                      setAds((p) =>
                        p.map((a, n) => (n === i ? { ...a, [key]: Number(e.target.value) } : a)),
                      )
                    }
                  />
                </Field>
              ))}
              <button
                type="button"
                className="icon-button"
                aria-label={`광고 ${i + 1} 삭제`}
                onClick={() => setAds((p) => p.filter((_, n) => n !== i))}
              >
                <Trash2 size={17} />
              </button>
            </div>
            <textarea
              rows={2}
              placeholder="이 광고에 속한 확인된 객체 이름 (한 줄에 하나, 선택)"
              aria-label={`광고 ${i + 1} 객체 이름`}
              value={ad.names}
              onChange={(e) =>
                setAds((p) => p.map((a, n) => (n === i ? { ...a, names: e.target.value } : a)))
              }
            />
          </div>
        ))}
        <details className="advanced">
          <summary>교체 가능한 원본 프레임 설정</summary>
          <Field
            label="확인된 객체 이름"
            hint="교체해도 되는 프레임의 실제 이름만 한 줄에 하나씩 입력하세요."
          >
            <textarea rows={3} value={replace} onChange={(e) => setReplace(e.target.value)} />
          </Field>
        </details>
        <FormError message={error} />
        <div className="modal-actions">
          <button className="button" type="button" onClick={close}>
            취소
          </button>
          <button className="button primary" disabled={busy}>
            템플릿 등록
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function AnalysisDialog({
  project,
  assets,
  extract,
  close,
  run,
  busy,
}: Common & { project: string; assets: Asset[]; extract: boolean }) {
  const api = useApi();
  const [sources, setSources] = useState<Record<string, string>>({});
  const [source, setSource] = useState('');
  const [page, setPage] = useState('');
  const [index, setIndex] = useState('0');
  const [error, setError] = useState('');
  const options = assets.filter((a) => a.data.type === 'source');
  return (
    <Modal
      title={extract ? '빈 템플릿 추출' : '원본 분석 실행'}
      description={
        extract
          ? '원본의 실제 한 면에서 편집 시작용 템플릿을 만듭니다.'
          : '소스별 서식·프레임과 기사 연결 근거를 추출합니다.'
      }
      close={close}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setError('');
          if (
            !extract &&
            (!Object.keys(sources).length ||
              Object.values(sources).some((v) => !v || Number(v) < 1) ||
              Object.keys(sources).length > 16)
          ) {
            setError('호수를 입력한 원본을 1~16개 선택해주세요.');
            return;
          }
          void run(async () => {
            await api.send(
              `/api/projects/${project}/${extract ? 'templates/extract' : 'analyses'}`,
              extract
                ? { source_asset_id: source, printed_page: Number(page), page_index: Number(index) }
                : {
                    sources: Object.entries(sources).map(([asset_id, issue]) => ({
                      asset_id,
                      issue: Number(issue),
                    })),
                  },
            );
            close();
          }, '작업을 접수했습니다. 자료실에서 진행 상태를 확인할 수 있습니다.');
        }}
      >
        {extract ? (
          <>
            <Field label="원본 IDML">
              <select required value={source} onChange={(e) => setSource(e.target.value)}>
                <option value="">원본 선택</option>
                {options.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.data.original_name}
                  </option>
                ))}
              </select>
            </Field>
            <div className="form-grid">
              <Field label="실제 면 번호">
                <input
                  type="number"
                  min={1}
                  max={999}
                  required
                  value={page}
                  onChange={(e) => setPage(e.target.value)}
                />
              </Field>
              <Field label="내부 페이지 인덱스" hint="0부터 시작합니다.">
                <input
                  type="number"
                  min={0}
                  max={999}
                  required
                  value={index}
                  onChange={(e) => setIndex(e.target.value)}
                />
              </Field>
            </div>
          </>
        ) : (
          <div className="source-options">
            {options.map((a) => (
              <div className="source-option" key={a.id}>
                <label>
                  <input
                    type="checkbox"
                    checked={a.id in sources}
                    onChange={(e) =>
                      setSources((prev) => {
                        const next = { ...prev };
                        if (e.target.checked) next[a.id] = '';
                        else delete next[a.id];
                        return next;
                      })
                    }
                  />
                  {a.data.original_name}
                </label>
                {a.id in sources && (
                  <input
                    aria-label={`${a.data.original_name} 호수`}
                    type="number"
                    min={1}
                    max={999999}
                    required
                    placeholder="호수"
                    value={sources[a.id]}
                    onChange={(e) => setSources((p) => ({ ...p, [a.id]: e.target.value }))}
                  />
                )}
              </div>
            ))}
          </div>
        )}
        {!options.length && (
          <div className="info-box">자료실에서 원본 IDML을 먼저 업로드해주세요.</div>
        )}
        <FormError message={error} />
        <div className="modal-actions">
          <button type="button" className="button" onClick={close}>
            취소
          </button>
          <button className="button primary" disabled={busy || !options.length}>
            작업 시작
          </button>
        </div>
      </form>
    </Modal>
  );
}

type Decision = { decision: '' | 'use' | 'omit'; ids: string[]; reason: string };
export function EditWizard({
  project,
  articles,
  templates,
  assets,
  close,
  run,
  busy,
  saved,
}: Common & {
  project: string;
  articles: Article[];
  templates: Template[];
  assets: Asset[];
  saved: (job: Job) => void;
}) {
  const api = useApi();
  const [step, setStep] = useState(0);
  const [templateId, setTemplate] = useState('');
  const [identity, setIdentity] = useState({
    issue: '',
    printed_page: '',
    section: '',
    publication_date: '',
  });
  const [instructions, setInstructions] = useState('');
  const [selected, setSelected] = useState<string[]>([]);
  const [decisions, setDecisions] = useState<Record<string, Decision>>({});
  const [ads, setAds] = useState<Record<string, string>>({});
  const [confirmed, setConfirmed] = useState(false);
  const [fonts, setFonts] = useState<string[]>([]);
  const [error, setError] = useState('');
  const template = templates.find((t) => t.id === templateId);
  const chosen = articles.filter((a) => selected.includes(a.id));
  function valid(index: number) {
    if (
      index === 0 &&
      (!template ||
        Object.values(identity).some((v) => !v.trim()) ||
        Number(identity.issue) < 1 ||
        Number(identity.printed_page) < 1)
    )
      return '템플릿과 지면 정보를 모두 입력해주세요.';
    if (
      index === 0 &&
      (!/^\d{4}-\d{2}-\d{2}$/.test(identity.publication_date) ||
        !Number.isFinite(Date.parse(identity.publication_date)) ||
        new Date(identity.publication_date).toISOString().slice(0, 10) !==
          identity.publication_date)
    )
      return '발행일을 YYYY-MM-DD 형식의 올바른 날짜로 입력해주세요.';
    if (
      index === 1 &&
      (!chosen.length ||
        chosen.some((a) => {
          const d = decisions[a.id];
          return (
            !d?.decision ||
            (d.decision === 'use' && !d.ids.length) ||
            (d.decision === 'omit' && !d.reason.trim())
          );
        }))
    )
      return '기사를 선택하고 기사마다 사진 사용 여부를 확인해주세요. 사진을 생략하면 이유를 적어주세요.';
    if (
      index === 2 &&
      (!confirmed || Object.keys(template?.data.ad_slots || {}).some((key) => !ads[key]))
    )
      return '모든 광고 자리의 사용 여부와 광고 검토 확인이 필요합니다.';
    return '';
  }
  function next() {
    const message = valid(step);
    setError(message);
    if (!message) setStep((s) => s + 1);
  }
  function submit(e: FormEvent) {
    e.preventDefault();
    for (let i = 0; i < 3; i++) {
      const message = valid(i);
      if (message) {
        setError(message);
        setStep(i);
        return;
      }
    }
    void run(async () => {
      const job = await api.send<Job>(`/api/projects/${project}/edit-jobs`, {
        template_id: templateId,
        article_ids: selected,
        ...identity,
        issue: Number(identity.issue),
        printed_page: Number(identity.printed_page),
        instructions,
        ads_reviewed: confirmed,
        ads: Object.fromEntries(Object.entries(ads).map(([k, v]) => [k, v === 'yes'])),
        photos: chosen.map((a) => ({
          article_id: a.id,
          decision: decisions[a.id].decision,
          asset_ids: decisions[a.id].ids,
          reason: decisions[a.id].reason,
        })),
        font_asset_ids: fonts,
      });
      saved(job);
      close();
    }, '편집 작업을 만들었습니다.');
  }
  const changeDecision = (id: string, value: Partial<Decision>) =>
    setDecisions((prev) => ({
      ...prev,
      [id]: { ...(prev[id] || { decision: '', ids: [], reason: '' }), ...value },
    }));
  return (
    <Modal
      title="새 지면 만들기"
      description="자료와 사용 여부를 확인하고 이번 작업의 편집 기준을 고정합니다."
      close={close}
      wide
      dirty={!!templateId || selected.length > 0}
    >
      <div className="wizard-steps">
        {['지면 설정', '기사·사진 선택', '광고·최종 확인'].map((title, i) => (
          <span key={title} className={i === step ? 'current' : i < step ? 'complete' : ''}>
            <i>{i < step ? <Check size={14} /> : i + 1}</i>
            {title}
          </span>
        ))}
      </div>
      <form onSubmit={submit}>
        {step === 0 && (
          <>
            <Field label="편집 템플릿">
              <select
                required
                value={templateId}
                onChange={(e) => {
                  setTemplate(e.target.value);
                  setAds({});
                  setConfirmed(false);
                }}
              >
                <option value="">템플릿 선택</option>
                {templates.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.data.name}
                  </option>
                ))}
              </select>
            </Field>
            {!templates.length && (
              <div className="info-box">
                자료·템플릿에서 편집 시작용 템플릿을 먼저 등록해주세요.
              </div>
            )}
            <div className="form-grid">
              {Object.entries({
                issue: '호수',
                printed_page: '실제 면 번호',
                section: '면명',
                publication_date: '발행일',
              }).map(([key, name]) => (
                <Field key={key} label={name}>
                  <input
                    required
                    type={['issue', 'printed_page'].includes(key) ? 'number' : 'text'}
                    placeholder={key === 'publication_date' ? 'YYYY-MM-DD' : undefined}
                    pattern={key === 'publication_date' ? '[0-9]{4}-[0-9]{2}-[0-9]{2}' : undefined}
                    min={1}
                    max={key === 'issue' ? 999999 : key === 'printed_page' ? 999 : undefined}
                    maxLength={256}
                    value={identity[key as keyof typeof identity]}
                    onChange={(e) => setIdentity((prev) => ({ ...prev, [key]: e.target.value }))}
                  />
                </Field>
              ))}
            </div>
            {template && (
              <p className="hint">
                템플릿 내부 페이지 인덱스: {template.data.page_index || 0} · 실제 면 번호는 위에
                별도로 입력합니다.
              </p>
            )}
            <Field label="이번 작업의 편집 지시">
              <textarea
                rows={3}
                maxLength={4096}
                value={instructions}
                onChange={(e) => setInstructions(e.target.value)}
              />
            </Field>
          </>
        )}
        {step === 1 && (
          <>
            <p className="hint">관련 사진이 있어도 모든 기사에 사진을 사용할 필요는 없습니다.</p>
            <div className="article-checklist">
              {articles.map((article) => {
                const checked = selected.includes(article.id);
                const decision = decisions[article.id];
                return (
                  <div key={article.id} className={`article-choice ${checked ? 'selected' : ''}`}>
                    <label className="article-choice-title">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={(e) =>
                          setSelected((prev) =>
                            e.target.checked
                              ? [...prev, article.id]
                              : prev.filter((id) => id !== article.id),
                          )
                        }
                      />
                      <span>
                        {article.data.title}
                        <small>
                          {article.data.body.length.toLocaleString()}자 · 사진{' '}
                          {article.data.photos?.length || 0}장
                        </small>
                      </span>
                    </label>
                    {checked && (
                      <div className="photo-decision">
                        <div className="choice-buttons">
                          <button
                            type="button"
                            className={decision?.decision === 'use' ? 'chosen' : ''}
                            disabled={!article.data.photos?.length}
                            onClick={() =>
                              changeDecision(article.id, { decision: 'use', reason: '' })
                            }
                          >
                            <Image size={16} />
                            사진 사용
                          </button>
                          <button
                            type="button"
                            className={decision?.decision === 'omit' ? 'chosen' : ''}
                            onClick={() =>
                              changeDecision(article.id, { decision: 'omit', ids: [] })
                            }
                          >
                            <FileText size={16} />
                            사진 없이 편집
                          </button>
                        </div>
                        {decision?.decision === 'omit' && (
                          <input
                            required
                            aria-label={`${article.data.title} 사진 생략 이유`}
                            placeholder="사진을 사용하지 않는 이유"
                            maxLength={4096}
                            value={decision.reason}
                            onChange={(e) => changeDecision(article.id, { reason: e.target.value })}
                          />
                        )}
                        {decision?.decision === 'use' && (
                          <div className="photo-checks">
                            {article.data.photos?.map((photo) => {
                              const id = canonical(photo.asset_id);
                              return (
                                <label key={id}>
                                  <AssetImage id={id} />
                                  <span>
                                    <input
                                      type="checkbox"
                                      checked={decision.ids.includes(id)}
                                      onChange={(e) =>
                                        changeDecision(article.id, {
                                          ids: e.target.checked
                                            ? [...decision.ids, id]
                                            : decision.ids.filter((p) => p !== id),
                                        })
                                      }
                                    />
                                    {photo.caption || '캡션 없음'}
                                  </span>
                                </label>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
            {!articles.length && (
              <div className="info-box">원고 보관함에서 기사를 먼저 등록해주세요.</div>
            )}
          </>
        )}
        {step === 2 && (
          <>
            <div className="summary-strip">
              <CheckCircle2 size={23} />
              <div>
                <strong>
                  {identity.issue}호 · {identity.printed_page}면 · {identity.section}
                </strong>
                <span>
                  {chosen.length}개 기사 ·{' '}
                  {chosen.reduce((n, a) => n + (decisions[a.id]?.ids.length || 0), 0)}장 사진 ·{' '}
                  {template?.data.name}
                </span>
              </div>
            </div>
            <h3 className="section-label">광고 사용 여부</h3>
            {Object.entries(template?.data.ad_slots || {}).map(([key, rect]) => (
              <Field
                key={key}
                label={key}
                hint={`${rect.width} × ${rect.height} pt · (${rect.x}, ${rect.y})`}
              >
                <select
                  required
                  value={ads[key] || ''}
                  onChange={(e) => setAds((p) => ({ ...p, [key]: e.target.value }))}
                >
                  <option value="">사용 여부를 선택하세요</option>
                  <option value="yes">광고 있음 · 해당 공간 비우기</option>
                  <option value="no">광고 없음 · 기사 편집에 사용</option>
                </select>
              </Field>
            ))}
            {!Object.keys(template?.data.ad_slots || {}).length && (
              <p className="hint">
                등록된 광고 자리가 없습니다. 원본과 템플릿을 확인한 후 아래 항목을 체크해주세요.
              </p>
            )}
            <label className="check-line">
              <input
                type="checkbox"
                checked={confirmed}
                onChange={(e) => setConfirmed(e.target.checked)}
              />
              원본과 광고 자리를 직접 확인했습니다.
            </label>
            {assets.some((a) => a.data.type === 'font') && (
              <details className="advanced">
                <summary>이 작업에 사용할 업로드 폰트</summary>
                <p className="hint">선택하지 않으면 서버의 기본 폰트 설정을 사용합니다.</p>
                {assets
                  .filter((a) => a.data.type === 'font')
                  .map((a) => (
                    <label className="check-line" key={a.id}>
                      <input
                        type="checkbox"
                        checked={fonts.includes(a.id)}
                        onChange={(e) =>
                          setFonts((p) =>
                            e.target.checked ? [...p, a.id] : p.filter((id) => id !== a.id),
                          )
                        }
                      />
                      {a.data.original_name}
                    </label>
                  ))}
              </details>
            )}
            <div className="info-box">
              현재 원고·템플릿·사용자 정책은 작업 스냅샷으로 보존됩니다. 이후 원고를 고쳐도 이
              작업의 원문은 바뀌지 않습니다.
            </div>
          </>
        )}
        <FormError message={error} />
        <div className="modal-actions">
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => (step ? (setStep((s) => s - 1), setError('')) : close())}
          >
            {step ? '이전' : '취소'}
          </button>
          {step < 2 ? (
            <button type="button" className="button primary" onClick={next}>
              다음
            </button>
          ) : (
            <button className="button primary" disabled={busy}>
              편집 작업 만들기
            </button>
          )}
        </div>
      </form>
    </Modal>
  );
}
