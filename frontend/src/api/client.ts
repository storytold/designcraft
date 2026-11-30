import type { components } from './schema';

export type Schema = components['schemas'];
export type Resource<T> = {
  id: string;
  project_id: string;
  kind: string;
  version: number;
  created_at: string;
  updated_at: string;
  data: T;
};
export type Project = Resource<Schema['ProjectInput']>;
export type Article = Resource<Schema['ArticleInput']>;
export type Asset = Resource<Schema['AssetData']>;
export type Template = Resource<Schema['TemplateInput']>;
export type Job = Resource<Schema['EditJobData']>;
export type Analysis = Resource<Schema['AnalysisData']>;
export type Policy = { id: string; version: number; data: Schema['PolicyData'] };
export type ArticleImportResult = Schema['ArticleImportResult'];
export type FileInfo = Schema['FileInfo'];
export type Attempt = Schema['AttemptData'];
export type Kind = 'article' | 'asset' | 'template' | 'edit-job' | 'analysis';
export type Collection<T> = { items: T[]; total: number; limit: number; offset: number };
export type Capabilities = {
  model: { configured: boolean; adapter: string };
  cli_available: boolean;
  renderer_available: boolean;
  pdf_preview_available: boolean;
  max_upload_bytes: number;
  okinews_nas_configured?: boolean;
};
export const canonical = (id: string) => id.replaceAll('-', '');
export const isActive = (status: string) => ['queued', 'running', 'cancelling'].includes(status);

export function saveBlob(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

function detail(value: unknown): string {
  if (typeof value === 'string') return value;
  if (Array.isArray(value))
    return value
      .map((v) => {
        if (v && typeof v === 'object' && 'msg' in v) return String(v.msg);
        return detail(v);
      })
      .join(' · ');
  if (value && typeof value === 'object') return JSON.stringify(value);
  return '요청을 처리하지 못했습니다.';
}

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

export class ApiClient {
  constructor(private token = '') {}

  async response(path: string, init: RequestInit = {}) {
    if (!/^\/(api(?:\/|$)|renders(?:\/|$)|healthz$)/.test(path))
      throw new Error('허용되지 않은 API 경로입니다.');
    const headers = new Headers(init.headers);
    if (this.token) headers.set('Authorization', `Bearer ${this.token}`);
    let response: Response;
    try {
      response = await fetch(path, {
        ...init,
        headers,
        signal: init.signal || AbortSignal.timeout(120_000),
      });
    } catch (error) {
      if (init.signal?.aborted) throw error;
      throw new Error('서버에 연결할 수 없습니다. 백엔드 실행 상태와 연결 설정을 확인해주세요.');
    }
    if (!response.ok) {
      const body = await response.json().catch(() => ({}));
      const fallback = `서버가 요청을 처리하지 못했습니다 (HTTP ${response.status}). 백엔드 상태를 확인해주세요.`;
      const message =
        response.status === 401
          ? 'API 인증이 필요합니다. 연결 설정에서 토큰을 입력해주세요.'
          : response.status === 409
            ? `다른 작업으로 상태가 바뀌었거나 현재 상태에서 실행할 수 없습니다. 새로고침 후 확인해주세요. ${detail(body.detail)}`
            : detail(body.detail || (Object.keys(body).length ? body : fallback));
      throw new ApiError(response.status, message);
    }
    return response;
  }

  async get<T>(path: string, signal?: AbortSignal): Promise<T> {
    return (await this.response(path, { signal })).json();
  }

  async send<T>(path: string, body?: unknown, method = 'POST'): Promise<T> {
    return (
      await this.response(path, {
        method,
        headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
      })
    ).json();
  }

  async upload(project: string, type: string, file: File): Promise<Asset> {
    const body = new FormData();
    body.set('type', type);
    body.set('file', file);
    return (
      await this.response(`/api/projects/${project}/assets`, {
        method: 'POST',
        body,
        // Allow the server's configurable upload deadline (up to one hour).
        signal: AbortSignal.timeout(3_720_000),
      })
    ).json();
  }

  async importArticles(project: string, file: File): Promise<ArticleImportResult> {
    const body = new FormData();
    body.set('file', file);
    return (
      await this.response(`/api/projects/${project}/article-packages`, {
        method: 'POST',
        body,
        signal: AbortSignal.timeout(3_720_000),
      })
    ).json();
  }

  async download(path: string, name: string) {
    const blob = await (await this.response(path)).blob();
    saveBlob(blob, name);
  }

  async remove(id: string) {
    await this.response(`/api/resources/${id}`, { method: 'DELETE' });
  }
}

export type Notice = { tone: 'success' | 'error'; message: string } | null;
export type Run = (task: () => Promise<unknown>, success?: string) => Promise<boolean>;
export const assetTypes: Record<string, string> = {
  source: '기존 신문 IDML · 패키지 ZIP',
  template: '템플릿 IDML · 패키지 ZIP',
  photo: '사진',
  reference: '참고 PDF',
  font: '프로젝트 공통 폰트',
  'article-package': '기사·사진 ZIP 원본',
};
export const statuses: Record<string, string> = {
  awaiting_plan: '배치 계획 대기',
  awaiting_input: '답변 필요',
  queued: '대기 중',
  running: '편집 중',
  cancelling: '취소 중',
  succeeded: '검수 대기',
  failed: '실패',
  cancelled: '취소됨',
  accepted: '최종 채택',
};
export const reviewLabels: Record<string, string> = {
  identity: '면 정보와 고정 요소',
  article_flow: '기사 연결과 읽기 흐름',
  whitespace: '여백과 단 정렬',
  photos: '사진·캡션·크롭',
  separators: '구분선과 간격',
  fonts: '폰트와 글자 표시',
  preflight: '기술 진단 확인',
};
export function dateLabel(value: string) {
  return new Date(value).toLocaleString('ko-KR', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}
export function bytes(value: number) {
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GB`;
  return value < 1024 * 1024
    ? `${Math.max(1, Math.round(value / 1024))} KB`
    : `${(value / (1024 * 1024)).toFixed(1)} MB`;
}
