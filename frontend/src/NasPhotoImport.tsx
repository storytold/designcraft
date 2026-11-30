import { useState } from 'react';
import { type Asset, type Run } from './api/client';
import { Field, FormError, useApi } from './components';

type PhotoPage = { names: string[]; folders: string[]; next_offset: number | null };
type SelectedPhoto = { subfolder: string; name: string };

export function NasPhotoImport({
  project,
  busy,
  run,
  attach,
}: {
  project: string;
  busy: boolean;
  run: Run;
  attach: (asset: Asset) => void;
}) {
  const api = useApi();
  const endpoint = '/api/projects/' + project + '/imports/nas/photos';
  const [folder, setFolder] = useState('');
  const [listing, setListing] = useState<{ subfolder: string; page: PhotoPage }>();
  const [selected, setSelected] = useState<SelectedPhoto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');

  async function listPhotos(subfolder = '', offset = 0) {
    const name = folder.trim();
    if (!name) return;
    setLoading(true);
    setError('');
    try {
      const params = new URLSearchParams({ folder: name, subfolder, offset: String(offset) });
      const page = await api.get<PhotoPage>(endpoint + '?' + params);
      setListing((previous) => ({
        subfolder,
        page: {
          names: [...new Set([...(offset ? previous?.page.names || [] : []), ...page.names])],
          folders: [
            ...new Set([...(offset ? previous?.page.folders || [] : []), ...(page.folders ?? [])]),
          ],
          next_offset: page.next_offset,
        },
      }));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : 'NAS 폴더를 불러오지 못했습니다.');
    } finally {
      setLoading(false);
    }
  }

  async function importSelected() {
    if (!listing) return;
    setError('');
    const failures: string[] = [];
    await run(async () => {
      for (const photo of selected) {
        const params = new URLSearchParams({ folder: folder.trim(), ...photo });
        try {
          const asset = await api.send<Asset>(endpoint + '?' + params);
          attach(asset);
          setSelected((current) => current.filter((item) => item !== photo));
        } catch (cause) {
          const message = cause instanceof Error ? cause.message : '사진을 가져오지 못했습니다.';
          const path = photo.subfolder ? photo.subfolder + '/' + photo.name : photo.name;
          failures.push(path + ' · ' + message);
        }
      }
      if (failures.length) setError(failures.join('\n'));
    });
  }

  const parts = listing?.subfolder ? listing.subfolder.split('/') : [];
  const disabled = busy || loading;

  return (
    <details className="info-box">
      <summary>옥천신문 NAS에서 사진 가져오기</summary>
      <Field
        label="호수 폴더 이름"
        hint="편집국공유문서 / 기사집배신 / 사진 아래의 호수 이름을 입력하세요. 예: 1867호"
      >
        <input
          value={folder}
          maxLength={255}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault();
              if (!disabled) void listPhotos();
            }
          }}
          onChange={(event) => {
            setFolder(event.target.value);
            setListing(undefined);
            setSelected([]);
            setError('');
          }}
          disabled={disabled}
        />
      </Field>
      <button
        type="button"
        className="btn button"
        disabled={disabled || !folder.trim()}
        onClick={() => void listPhotos()}
      >
        {loading ? 'NAS 목록을 가져오는 중…' : '사진 목록 보기'}
      </button>
      {listing && (
        <>
          <nav aria-label="현재 NAS 폴더">
            {[folder.trim(), ...parts].map((name, index) => (
              <button
                key={index}
                type="button"
                className="btn button small"
                aria-current={index === parts.length ? 'location' : undefined}
                disabled={disabled || index === parts.length}
                onClick={() => void listPhotos(parts.slice(0, index).join('/'))}
              >
                {name}
              </button>
            ))}
          </nav>
          {listing.page.folders.length > 0 && (
            <fieldset>
              <legend>하위 폴더</legend>
              {listing.page.folders.map((name) => (
                <button
                  key={name}
                  type="button"
                  className="btn button small"
                  disabled={disabled}
                  onClick={() => void listPhotos([...parts, name].join('/'))}
                >
                  {name}
                </button>
              ))}
            </fieldset>
          )}
          <fieldset>
            <legend>가져올 사진</legend>
            {listing.page.names.length === 0 && listing.page.next_offset === null && (
              <p>이 위치에 직접 저장된 JPG·PNG 사진이 없습니다.</p>
            )}
            {listing.page.names.map((name) => {
              const photo = selected.find(
                (item) => item.subfolder === listing.subfolder && item.name === name,
              );
              return (
                <label className="check-line" key={name}>
                  <input
                    type="checkbox"
                    checked={!!photo}
                    disabled={disabled}
                    onChange={(event) => {
                      const checked = event.target.checked;
                      setSelected((current) =>
                        checked
                          ? [...current, { subfolder: listing.subfolder, name }]
                          : current.filter((item) => item !== photo),
                      );
                    }}
                  />
                  {name}
                </label>
              );
            })}
          </fieldset>
          {listing.page.next_offset !== null && (
            <button
              type="button"
              className="btn button"
              disabled={disabled}
              onClick={() => void listPhotos(listing.subfolder, listing.page.next_offset ?? 0)}
            >
              목록 더 보기
            </button>
          )}
          {selected.some((photo) => photo.subfolder !== listing.subfolder) && (
            <p className="hint">다른 폴더에서 선택한 사진도 함께 가져옵니다.</p>
          )}
          <button
            type="button"
            className="btn button"
            disabled={disabled || !selected.length}
            onClick={() => void importSelected()}
          >
            선택한 사진 가져오기{selected.length ? ' (' + selected.length + '장)' : ''}
          </button>
        </>
      )}
      <FormError message={error} />
    </details>
  );
}
