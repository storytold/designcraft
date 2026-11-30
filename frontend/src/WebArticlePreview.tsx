import { useState } from 'react';
import { FileText } from 'lucide-react';
import { canonical, saveBlob, type Article, type Asset, type Job, type Schema } from './api/client';
import { AssetImage, Empty, Field, FormError, Modal, useApi } from './components';

type Snapshot = {
  articles: Article[];
  request: { issue: number; printed_page: number; photos?: Schema['PhotoDecision'][] };
};

export function WebArticlePreview({ job, disabled }: { job: Job; disabled: boolean }) {
  const api = useApi();
  const [open, setOpen] = useState(false);
  const [articleId, setArticleId] = useState('');
  const [selections, setSelections] = useState<Record<string, string[]>>({});
  const [inspectedPhoto, setInspectedPhoto] = useState('');
  const [downloading, setDownloading] = useState(false);
  const [downloadError, setDownloadError] = useState('');
  const snapshot = job.data.snapshot as Snapshot;
  const articles = snapshot.articles || [];
  const article = articles.find(({ id }) => id === articleId) || articles[0];
  const selected = article ? selections[article.id] || [] : [];
  const candidates = (article?.data.photos || [])
    .map((photo, index) => ({
      id: canonical(photo.asset_id),
      label: `사진 ${index + 1}`,
      caption: photo.caption || '',
    }))
    .filter(({ id }, index, photos) => photos.findIndex((photo) => photo.id === id) === index);
  const printPhotos = new Set(
    snapshot.request.photos
      ?.find((decision) => article && canonical(decision.article_id) === canonical(article.id))
      ?.asset_ids?.map(canonical),
  );
  const inspected = candidates.find(({ id }) => id === inspectedPhoto);
  const webPhotos = selected.flatMap((id) => {
    const photo = candidates.find((candidate) => candidate.id === id);
    return photo ? [photo] : [];
  });
  const ready = webPhotos.length >= 3 && webPhotos.length <= 4;

  function togglePhoto(id: string) {
    if (!article) return;
    const key = article.id;
    setSelections((previous) => {
      const current = previous[key] || [];
      const next = current.includes(id)
        ? current.filter((photo) => photo !== id)
        : current.length < 4
          ? [...current, id]
          : current;
      return { ...previous, [key]: next };
    });
  }

  function downloadText() {
    if (!article || !ready) return;
    const { title, subtitle, reporter, body } = article.data;
    const captions = webPhotos.map(({ caption }, index) => `사진 ${index + 1}: ${caption}`);
    const text = [
      [title, subtitle, reporter].filter(Boolean).join('\n'),
      body,
      captions.join('\n'),
    ].join('\n\n');
    const { issue, printed_page } = snapshot.request;
    saveBlob(
      new Blob([text], { type: 'text/plain;charset=utf-8' }),
      `${issue}호_${printed_page}면_${article.id.slice(0, 8)}_웹기사.txt`,
    );
  }

  async function downloadPhoto(id: string, number: number) {
    setDownloading(true);
    setDownloadError('');
    try {
      const asset = await api.get<Asset>(`/api/resources/${id}`);
      await api.download(`/api/assets/${id}/download`, `${number}_${asset.data.original_name}`);
    } catch (error) {
      setDownloadError(error instanceof Error ? error.message : '사진을 다운로드하지 못했습니다.');
    } finally {
      setDownloading(false);
    }
  }

  return (
    <>
      <button className="btn button" disabled={disabled} onClick={() => setOpen(true)}>
        <FileText size={16} />
        웹 기사 미리보기
      </button>
      {open && (
        <Modal title="웹 기사 미리보기" close={() => setOpen(false)} wide>
          {article ? (
            <div className="web-article-preview">
              <Field label="최종 지면에 포함된 기사">
                <select
                  value={article.id}
                  disabled={downloading}
                  onChange={(event) => {
                    setArticleId(event.target.value);
                    setInspectedPhoto('');
                    setDownloadError('');
                  }}
                >
                  {articles.map(({ id, data }) => (
                    <option key={id} value={id}>
                      {data.title}
                    </option>
                  ))}
                </select>
              </Field>
              <fieldset className="web-photo-picker">
                <legend>웹 게시용 사진</legend>
                <p className="hint" role="status">
                  {selected.length}/4장 선택 · 3~4장을 선택하세요. 선택한 순서대로 표시됩니다.
                </p>
                {candidates.length ? (
                  <ul>
                    {candidates.map(({ id, label, caption }) => (
                      <li key={id}>
                        <label className="check-line">
                          <input
                            type="checkbox"
                            checked={selected.includes(id)}
                            disabled={downloading || (selected.length === 4 && !selected.includes(id))}
                            onChange={() => togglePhoto(id)}
                          />
                          <span>
                            {label}
                            {printPhotos.has(id) && ' · 지면용'}
                            {caption && ` · ${caption}`}
                          </span>
                        </label>
                        <button
                          className="btn button"
                          aria-label={`${label} 원본 보기`}
                          aria-pressed={inspectedPhoto === id}
                          onClick={() => setInspectedPhoto(inspectedPhoto === id ? '' : id)}
                        >
                          원본 보기
                        </button>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="hint">채택한 지면의 원고에 연결된 사진이 없습니다.</p>
                )}
                {inspected && (
                  <AssetImage key={inspected.id} id={inspected.id} alt={inspected.label} />
                )}
              </fieldset>
              <div>
                <button className="btn button" onClick={downloadText} disabled={!ready}>
                  기사 TXT 받기
                </button>
                <FormError message={downloadError} />
              </div>
              <article className="web-article-copy">
                <h3>{article.data.title}</h3>
                {article.data.subtitle && <p>{article.data.subtitle}</p>}
                {article.data.reporter && <p className="muted">{article.data.reporter}</p>}
                <p className="web-article-body">{article.data.body}</p>
                {webPhotos.map(({ id, caption }, index) => (
                  <figure key={id}>
                    <AssetImage id={id} alt={`웹 사진 ${index + 1}`} />
                    {caption && <figcaption>{caption}</figcaption>}
                    <button
                      className="btn button"
                      disabled={!ready || downloading}
                      onClick={() => void downloadPhoto(id, index + 1)}
                    >
                      웹 사진 {index + 1} 받기
                    </button>
                  </figure>
                ))}
              </article>
            </div>
          ) : (
            <Empty title="미리 볼 기사가 없습니다." />
          )}
        </Modal>
      )}
    </>
  );
}
