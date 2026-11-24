import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { AlertCircle, Check, FileText, LoaderCircle, X, Download } from 'lucide-react';
import { ApiClient, statuses, type FileInfo, type Run } from './api/client';

export const ClientContext = createContext(new ApiClient());
export const useApi = () => useContext(ClientContext);
export function Empty({
  title,
  children,
  action,
}: {
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="empty">
      <span className="empty-icon">
        <FileText size={29} strokeWidth={1.4} />
      </span>
      <h3>{title}</h3>
      {children && <p>{children}</p>}
      {action}
    </div>
  );
}
export function Badge({ status, label }: { status: string; label?: string }) {
  return (
    <span className={`badge status-${status}`}>
      {['running', 'queued', 'cancelling'].includes(status) && (
        <LoaderCircle size={12} className="spin" />
      )}
      {status === 'accepted' && <Check size={12} />} {label || statuses[status] || status}
    </span>
  );
}
export function Field({
  label,
  children,
  hint,
  wide = false,
}: {
  label: string;
  children: ReactNode;
  hint?: string;
  wide?: boolean;
}) {
  return (
    <label className={`field ${wide ? 'wide' : ''}`}>
      <span>{label}</span>
      {children}
      {hint && <small>{hint}</small>}
    </label>
  );
}
export function FormError({ message }: { message: string }) {
  return message ? (
    <div role="alert" className="form-error">
      <AlertCircle size={17} />
      {message}
    </div>
  ) : null;
}
export function Modal({
  title,
  description,
  children,
  close,
  wide = false,
  dirty = false,
}: {
  title: string;
  description?: string;
  children: ReactNode;
  close: () => void;
  wide?: boolean;
  dirty?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const requestClose = () => {
    if (!dirty || window.confirm('작성 중인 내용이 있습니다. 닫을까요?')) close();
  };
  const closeRef = useRef(requestClose);
  closeRef.current = requestClose;
  useEffect(() => {
    const dialog = ref.current!;
    const previous = document.activeElement as HTMLElement | null;
    dialog.showModal();
    dialog
      .querySelector<HTMLElement>(
        'input:not([type="file"]):not([disabled]), textarea:not([disabled]), select:not([disabled])',
      )
      ?.focus();
    const cancel = (event: Event) => {
      event.preventDefault();
      closeRef.current();
    };
    dialog.addEventListener('cancel', cancel);
    return () => {
      dialog.removeEventListener('cancel', cancel);
      dialog.close();
      previous?.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className={`modal ${wide ? 'modal-wide' : ''}`}
      aria-labelledby="dialog-title"
    >
      <div className="modal-head">
        <div>
          <h2 id="dialog-title">{title}</h2>
          {description && <p>{description}</p>}
        </div>
        <button className="icon-button" aria-label="닫기" onClick={requestClose}>
          <X size={21} />
        </button>
      </div>
      {children}
    </dialog>
  );
}
export function useBlob(path: string | undefined) {
  const api = useApi();
  const [state, setState] = useState<{ url?: string; error?: string }>({});
  useEffect(() => {
    setState({});
    if (!path) return;
    const controller = new AbortController();
    let objectUrl: string | undefined;
    api
      .response(path, { signal: controller.signal })
      .then((r) => r.blob())
      .then((blob) => {
        if (controller.signal.aborted) return;
        objectUrl = URL.createObjectURL(blob);
        setState({ url: objectUrl });
      })
      .catch((error) => {
        if (!controller.signal.aborted) setState({ error: String(error.message) });
      });
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [path, api]);
  return state;
}
export function AssetImage({ id, alt = '기사 사진' }: { id: string; alt?: string }) {
  const { url, error } = useBlob(`/api/assets/${id}/download`);
  return url ? (
    <img className="asset-image" src={url} alt={alt} loading="lazy" />
  ) : (
    <div className="image-placeholder" aria-label={error || '사진 불러오는 중'}>
      <FileText size={22} />
    </div>
  );
}
export function DownloadFiles({ files, run }: { files: FileInfo[]; run: Run }) {
  const api = useApi();
  return (
    <div className="file-list">
      {files.map((file) => (
        <button
          key={file.name}
          className="file-link"
          onClick={() => void run(() => api.download(file.download_url, file.name))}
        >
          <FileText size={16} />
          <span>{file.name}</span>
          <Download size={15} />
        </button>
      ))}
    </div>
  );
}
export function JsonViewer({
  title,
  path,
  close,
}: {
  title: string;
  path: string;
  close: () => void;
}) {
  const api = useApi();
  const [content, setContent] = useState('불러오는 중…');
  useEffect(() => {
    const c = new AbortController();
    api
      .get(path, c.signal)
      .then((value) => setContent(JSON.stringify(value, null, 2).slice(0, 60_000)))
      .catch((e) => {
        if (!c.signal.aborted) setContent(e.message);
      });
    return () => c.abort();
  }, [api, path]);
  return (
    <Modal
      title={title}
      description="분석 관찰과 미확정 관계를 원본 데이터로 확인합니다. 긴 결과는 다운로드해 확인하세요."
      close={close}
      wide
    >
      <pre className="json-view">{content}</pre>
    </Modal>
  );
}
