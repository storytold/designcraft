"""Versioned frontend and model-adapter contract. Coordinates are spread points."""

from typing import Annotated, Any, Generic, Literal, TypeVar
from uuid import UUID

from pydantic import BaseModel, ConfigDict, Field, model_validator

Text = Annotated[str, Field(max_length=4096)]
ID = UUID


class Input(BaseModel):
    model_config = ConfigDict(extra="forbid", allow_inf_nan=False)


class ProjectInput(Input):
    name: str = Field(min_length=1, max_length=256)


class Photo(Input):
    asset_id: ID
    caption: Text = ""


class ArticleInput(Input):
    title: str = Field(min_length=1, max_length=4096)
    subtitle: Text = ""
    body: str = Field(min_length=1, max_length=200_000)
    reporter: Text = ""
    importance: Literal["lead", "normal", "brief"] | None = None
    photos: list[Photo] = Field(default_factory=list, max_length=32)
    instructions: Text = ""


class ArticleUpdate(ArticleInput):
    expected_version: int = Field(ge=1)


class PolicyInput(Input):
    expected_version: int = Field(ge=0)
    text: str = Field(max_length=262_144)
    page_exceptions: dict[str, list[Text]] = Field(default_factory=dict, max_length=128)

    @model_validator(mode="after")
    def bounded_rules(self):
        lines = [
            s.strip()
            for s in self.text.splitlines()
            if s.strip() and not s.lstrip().startswith("#")
        ]
        if len(lines) > 512 or any(len(s) > 4096 for s in lines):
            raise ValueError("At most 512 active rules, each at most 4096 characters")
        if any(len(rules) > 512 for rules in self.page_exceptions.values()):
            raise ValueError("Too many page exceptions")
        return self


class Rect(Input):
    x: float = Field(ge=-100_000, le=100_000)
    y: float = Field(ge=-100_000, le=100_000)
    width: float = Field(gt=0, le=20_000)
    height: float = Field(gt=0, le=20_000)

    def bounds(self):
        return [self.x, self.y, self.x + self.width, self.y + self.height]


class TemplateInput(Input):
    name: str = Field(min_length=1, max_length=256)
    asset_id: ID
    guide: str = Field(default="", max_length=100_000)
    observations: dict[str, Any] = Field(default_factory=dict)
    analysis_id: ID | None = None
    page_index: int = Field(default=0, ge=0, le=999)
    # Explicit names of editable objects; no proximity-based deletion of source content.
    replaceable_names: list[Text] = Field(default_factory=list, max_length=512)
    ad_slots: dict[str, Rect] = Field(default_factory=dict, max_length=32)
    ad_slot_names: dict[str, list[Text]] = Field(default_factory=dict, max_length=32)

    @model_validator(mode="after")
    def ad_names(self):
        if not set(self.ad_slot_names) <= set(self.ad_slots):
            raise ValueError("Ad object names must refer to defined slots")
        if sum(map(len, self.ad_slot_names.values())) > 512:
            raise ValueError("Too many ad objects")
        return self


class TemplateExtraction(Input):
    source_asset_id: ID
    page_index: int = Field(ge=0, le=999)
    printed_page: int = Field(ge=1, le=999)


class AnalysisAsset(Input):
    analysis_id: ID
    filename: str = Field(min_length=1, max_length=256)


class Source(Input):
    asset_id: ID
    issue: int = Field(ge=1, le=999999)


class AnalysisInput(Input):
    sources: list[Source] = Field(min_length=1, max_length=16)


class PhotoDecision(Input):
    article_id: ID
    decision: Literal["use", "omit"]
    asset_ids: list[ID] = Field(default_factory=list, max_length=32)
    reason: Text = ""

    @model_validator(mode="after")
    def consistency(self):
        if (self.decision == "use") != bool(self.asset_ids):
            raise ValueError("use requires photos; omit requires an empty asset_ids list")
        if self.decision == "omit" and not self.reason.strip():
            raise ValueError("Record the reason for omitting photos")
        return self


class EditInput(Input):
    template_id: ID
    article_ids: list[ID] = Field(min_length=1, max_length=64)
    issue: int = Field(ge=1, le=999999)
    printed_page: int = Field(ge=1, le=999)
    section: str = Field(min_length=1, max_length=256)
    publication_date: str = Field(min_length=1, max_length=64)
    instructions: Text = ""
    # Every known slot is answered independently; no assumed two-ad limit.
    ads: dict[str, bool] = Field(default_factory=dict, max_length=32)
    ads_reviewed: bool = False
    photos: list[PhotoDecision] = Field(min_length=1, max_length=64)
    # Omitted/null uses all project fonts. An explicit list overrides that default.
    font_asset_ids: list[ID] | None = Field(default=None, max_length=128)


class Style(Input):
    size: float = Field(default=11, ge=4, le=144)
    leading: float = Field(default=14, ge=4, le=200)
    font_family: str | None = Field(default=None, min_length=1, max_length=128)


class TextPlacement(Input):
    article_id: ID
    field: Literal["title", "subtitle", "body", "reporter", "caption"]
    photo_asset_id: ID | None = None
    frames: list[Rect] = Field(min_length=1, max_length=40)
    style: Style = Field(default_factory=Style)


class PhotoPlacement(Input):
    article_id: ID
    asset_id: ID
    rect: Rect
    fitting: Literal["fillProportionally", "fitProportionally"] = "fillProportionally"


class IdentityPlacement(Input):
    field: Literal["issue", "printed_page", "section", "publication_date"]
    rect: Rect
    style: Style = Field(default_factory=Style)


class Separator(Input):
    orientation: Literal["horizontal", "vertical"] = "horizontal"
    rect: Rect

    @model_validator(mode="after")
    def thin_rectangle(self):
        thickness = self.rect.height if self.orientation == "horizontal" else self.rect.width
        if thickness > 10:
            raise ValueError("Separator thickness must be at most 10 points")
        return self


class Plan(Input):
    expected_version: int = Field(ge=1)
    text: list[TextPlacement] = Field(min_length=1, max_length=512)
    photos: list[PhotoPlacement] = Field(default_factory=list, max_length=128)
    identity: list[IdentityPlacement] = Field(default_factory=list, max_length=4)
    separators: list[Separator] = Field(default_factory=list, max_length=128)
    rationale: Text = ""


class Revision(Input):
    expected_version: int = Field(ge=1)
    base_attempt: int | None = Field(default=None, ge=1, le=5)
    request: str = Field(min_length=1, max_length=16_000)


class ReviewItem(Input):
    key: str = Field(min_length=1, max_length=256)
    verdict: Literal["pass", "issue", "unmeasured"]
    evidence: str = Field(min_length=1, max_length=8192)


class Question(Input):
    id: str = Field(min_length=1, max_length=64, pattern=r"^[a-zA-Z0-9_-]+$")
    prompt: str = Field(min_length=1, max_length=4096)
    options: list[Text] = Field(default_factory=list, max_length=16)


class ClarificationRequest(Input):
    expected_version: int = Field(ge=1)
    questions: list[Question] = Field(min_length=1, max_length=16)


class Answers(Input):
    expected_version: int = Field(ge=1)
    answers: dict[str, Text] = Field(min_length=1, max_length=16)


class ReviewInput(Input):
    expected_version: int = Field(ge=1)
    pdf_visually_reviewed: bool
    items: list[ReviewItem] = Field(min_length=1, max_length=1024)
    notes: Text = ""


class Accept(Input):
    expected_version: int = Field(ge=1)
    attempt: int = Field(ge=1, le=5)
    acknowledge_remaining_issues: bool = False
    reason: Text = ""


Data = TypeVar("Data")


class Resource(BaseModel, Generic[Data]):
    id: str
    project_id: str
    kind: str
    version: int
    created_at: str
    updated_at: str
    data: Data


class ResourceList(BaseModel):
    items: list[Resource]
    total: int
    limit: int
    offset: int


class Event(BaseModel):
    sequence: int
    type: str
    at: str
    data: dict[str, Any]


class FileInfo(BaseModel):
    name: str
    size: int
    sha256: str
    download_url: str


class Output(BaseModel):
    model_config = ConfigDict(extra="allow")


class AssetData(Output):
    type: Literal["source", "template", "photo", "reference", "font", "article-package"]
    original_name: str
    entry: str
    size: int
    sha256: str


class ImportedArticle(BaseModel):
    id: str
    title: str
    source_path: str
    photo_count: int


class ArticleImportResult(BaseModel):
    package: Resource[AssetData]
    articles: list[ImportedArticle]
    photo_count: int
    warnings: list[str]


class PolicyData(Output):
    text: str
    rules: list[str]
    page_exceptions: dict[str, list[str]]
    origin: str


class AttemptData(Output):
    number: int
    status: Literal["queued", "running", "succeeded", "failed", "cancelled"]
    base_attempt: int | None = None
    plan: Plan
    files: list[FileInfo]
    error: str | None = None
    qa: dict[str, Any] | None = None
    review: ReviewInput | None = None


class EditJobData(Output):
    status: Literal[
        "awaiting_plan",
        "awaiting_input",
        "queued",
        "running",
        "cancelling",
        "succeeded",
        "failed",
        "cancelled",
        "accepted",
    ]
    snapshot: dict[str, Any]
    attempts: list[AttemptData]
    accepted_attempt: int | None
    base_attempt: int | None
    revision_requests: list[Revision]
    model_status: Literal["configured", "unconfigured"]
    error: str | None
    pending_questions: list[Question] = Field(default_factory=list)
    clarifications: list[dict[str, Any]] = Field(default_factory=list)


class AnalysisData(Output):
    status: Literal["queued", "running", "cancelling", "succeeded", "failed", "cancelled"]
    snapshot: dict[str, Any]
    files: list[FileInfo]
    result: dict[str, Any] | None = None
    error: str | None = None
