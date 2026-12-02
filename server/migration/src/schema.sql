-- VisualCI's whole schema, in one migration: storage was rebuilt from scratch on 3 Dec 2026 (sc-8868, sc-8890),
-- with no data or migrations kept from before. New migrations go after this one.

CREATE TABLE admin_audit (
    id bigint NOT NULL,
    user_id bigint,
    client text,
    agent text,
    tool text NOT NULL,
    arguments jsonb DEFAULT '{}'::jsonb NOT NULL,
    reason text,
    ok boolean NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE admin_audit_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE admin_audit_id_seq OWNED BY admin_audit.id;

CREATE TABLE baselines (
    id bigint NOT NULL,
    project_id bigint NOT NULL,
    build_name text NOT NULL,
    name text NOT NULL,
    platform text DEFAULT ''::text NOT NULL,
    environment text DEFAULT ''::text NOT NULL,
    branch text NOT NULL,
    commit_sha text NOT NULL,
    build_id bigint NOT NULL,
    snapshot_id bigint,
    approved_by bigint,
    approval text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    mode text DEFAULT 'ci'::text NOT NULL,
    review_id bigint
);

CREATE SEQUENCE baselines_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE baselines_id_seq OWNED BY baselines.id;

CREATE TABLE blobs (
    sha256 text NOT NULL,
    size bigint NOT NULL,
    content_type text NOT NULL,
    uploaded_at timestamp with time zone,
    pixel_fingerprint text,
    width integer,
    height integer,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE branch_checks (
    project_id bigint NOT NULL,
    branch text NOT NULL,
    checked_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE build_groups (
    build_id bigint NOT NULL,
    key text NOT NULL,
    hash text NOT NULL,
    snapshot_count integer NOT NULL,
    -- The client's group check (sc-8868): whether its hash matched the baseline's. NULL for a group the server
    -- recorded itself, because the build holds none of its rows (source_build_id).
    matched boolean,
    source_build_id bigint,
    shard integer,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE builds (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    project_id bigint NOT NULL,
    number integer NOT NULL,
    name text DEFAULT 'default'::text NOT NULL,
    nonce text,
    commit_sha text NOT NULL,
    branch text NOT NULL,
    pr_number integer,
    parent_commits text[] DEFAULT '{}'::text[] NOT NULL,
    mode text DEFAULT 'ci'::text NOT NULL,
    subset boolean DEFAULT false NOT NULL,
    state text DEFAULT 'receiving'::text NOT NULL,
    shard_total integer DEFAULT 1 NOT NULL,
    shards_finalized integer[] DEFAULT '{}'::integer[] NOT NULL,
    base_build_id bigint,
    review_state text DEFAULT 'none'::text NOT NULL,
    conclusion text,
    stats jsonb DEFAULT '{}'::jsonb NOT NULL,
    error text,
    finalized_at timestamp with time zone,
    completed_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    config jsonb,
    warnings jsonb DEFAULT '[]'::jsonb NOT NULL,
    environment text DEFAULT 'ci'::text NOT NULL,
    environment_info jsonb DEFAULT '{}'::jsonb NOT NULL,
    charged jsonb DEFAULT '{}'::jsonb NOT NULL,
    allow_empty boolean DEFAULT false NOT NULL,
    superseded_by_build_id bigint,
    forge_check_id text,
    error_code text,
    created_by_user_id bigint,
    group_depth integer,
    manifest_same_as_build_id bigint,
    CONSTRAINT builds_conclusion_check CHECK ((conclusion = ANY (ARRAY['unchanged'::text, 'changes'::text, 'failed'::text]))),
    CONSTRAINT builds_mode_check CHECK ((mode = ANY (ARRAY['ci'::text, 'local'::text]))),
    CONSTRAINT builds_review_state_check CHECK ((review_state = ANY (ARRAY['none'::text, 'pending'::text, 'approved'::text, 'rejected'::text, 'auto_approved'::text, 'superseded'::text, 'closed'::text]))),
    CONSTRAINT builds_state_check CHECK ((state = ANY (ARRAY['receiving'::text, 'processing'::text, 'completed'::text, 'failed'::text])))
);

CREATE SEQUENCE builds_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE builds_id_seq OWNED BY builds.id;

CREATE TABLE comment_threads (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    project_id bigint NOT NULL,
    branch text NOT NULL,
    snapshot_name text NOT NULL,
    platform text DEFAULT ''::text NOT NULL,
    page integer,
    side text DEFAULT 'head'::text NOT NULL,
    anchor jsonb DEFAULT '{"kind": "image"}'::jsonb NOT NULL,
    build_id bigint,
    resolved_at timestamp with time zone,
    resolved_by bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT comment_threads_side_check CHECK ((side = ANY (ARRAY['base'::text, 'head'::text])))
);

CREATE SEQUENCE comment_threads_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE comment_threads_id_seq OWNED BY comment_threads.id;

CREATE TABLE comments (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    thread_id bigint NOT NULL,
    user_id bigint,
    author_kind text NOT NULL,
    agent text,
    body text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT comments_author_kind_check CHECK ((author_kind = ANY (ARRAY['person'::text, 'agent'::text])))
);

CREATE SEQUENCE comments_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE comments_id_seq OWNED BY comments.id;

CREATE TABLE credit_transactions (
    id bigint NOT NULL,
    organization_id bigint NOT NULL,
    amount bigint NOT NULL,
    balance_after bigint NOT NULL,
    kind text NOT NULL,
    reference text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    project_id bigint,
    open_source_credits bigint DEFAULT 0 NOT NULL,
    CONSTRAINT credit_transactions_kind_check CHECK ((kind = ANY (ARRAY['purchase'::text, 'grant'::text, 'build'::text, 'render'::text, 'diff'::text, 'summary'::text, 'refund'::text, 'adjustment'::text, 'gallery'::text])))
);

CREATE SEQUENCE credit_transactions_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE credit_transactions_id_seq OWNED BY credit_transactions.id;

CREATE TABLE device_logins (
    id bigint NOT NULL,
    device_code_hash text NOT NULL,
    user_code text NOT NULL,
    client_name text NOT NULL,
    user_id bigint,
    approved_at timestamp with time zone,
    denied_at timestamp with time zone,
    consumed_at timestamp with time zone,
    expires_at timestamp with time zone NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE device_logins_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE device_logins_id_seq OWNED BY device_logins.id;

CREATE TABLE diffs (
    id bigint NOT NULL,
    base_image text NOT NULL,
    head_image text NOT NULL,
    options_key text NOT NULL,
    changed_pixels bigint NOT NULL,
    changed_fraction double precision NOT NULL,
    size_changed boolean NOT NULL,
    fingerprint text,
    result jsonb NOT NULL,
    overlay_blob text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE diffs_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE diffs_id_seq OWNED BY diffs.id;

CREATE TABLE emails (
    id bigint NOT NULL,
    kind text NOT NULL,
    dedupe_key text NOT NULL,
    organization_id bigint,
    user_id bigint,
    recipient text NOT NULL,
    data jsonb NOT NULL,
    subject text,
    text_body text,
    html_body text,
    state text DEFAULT 'pending'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    last_error text,
    claimed_at timestamp with time zone,
    sent_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    dismissed_at timestamp with time zone,
    CONSTRAINT emails_state_check CHECK ((state = ANY (ARRAY['pending'::text, 'sent'::text, 'failed'::text])))
);

CREATE SEQUENCE emails_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE emails_id_seq OWNED BY emails.id;

CREATE TABLE feedback (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    user_id bigint,
    project_id bigint,
    account text NOT NULL,
    title text NOT NULL,
    kind text NOT NULL,
    description text NOT NULL,
    impact text,
    task text,
    request_ids jsonb DEFAULT '[]'::jsonb NOT NULL,
    tool text,
    error text,
    suggestion text,
    category text,
    source text DEFAULT 'agent'::text NOT NULL,
    session text,
    agent jsonb,
    idempotency_key text,
    channel text NOT NULL,
    client text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    notified_at timestamp with time zone,
    handled_at timestamp with time zone,
    handled_by bigint,
    handled_note text
);

CREATE SEQUENCE feedback_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE feedback_id_seq OWNED BY feedback.id;

CREATE TABLE gitlab_instances (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    organization_id bigint NOT NULL,
    base_url text NOT NULL,
    client_id text NOT NULL,
    client_secret_enc text NOT NULL,
    created_by bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE gitlab_instances_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE gitlab_instances_id_seq OWNED BY gitlab_instances.id;

CREATE TABLE identities (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    forge text NOT NULL,
    forge_user_id text NOT NULL,
    login text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    site text DEFAULT ''::text NOT NULL
);

CREATE SEQUENCE identities_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE identities_id_seq OWNED BY identities.id;

CREATE TABLE ignored_changes (
    id bigint NOT NULL,
    project_id bigint NOT NULL,
    name text NOT NULL,
    platform text DEFAULT ''::text NOT NULL,
    fingerprint text NOT NULL,
    created_by bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE ignored_changes_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE ignored_changes_id_seq OWNED BY ignored_changes.id;

CREATE TABLE invitations (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    organization_id bigint NOT NULL,
    email text,
    forge text,
    login text,
    role text NOT NULL,
    invited_by bigint,
    accepted_by bigint,
    accepted_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    for_user_id bigint,
    CONSTRAINT invitations_check CHECK (((email IS NOT NULL) <> (login IS NOT NULL))),
    CONSTRAINT invitations_check1 CHECK (((login IS NULL) = (forge IS NULL))),
    CONSTRAINT invitations_role_check CHECK ((role = ANY (ARRAY['admin'::text, 'member'::text, 'read'::text])))
);

CREATE SEQUENCE invitations_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE invitations_id_seq OWNED BY invitations.id;

CREATE TABLE memberships (
    id bigint NOT NULL,
    organization_id bigint NOT NULL,
    user_id bigint NOT NULL,
    role text DEFAULT 'member'::text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    source text NOT NULL,
    synced_at timestamp with time zone,
    CONSTRAINT memberships_role_check CHECK ((role = ANY (ARRAY['admin'::text, 'member'::text, 'read'::text]))),
    CONSTRAINT memberships_source_check CHECK ((source = ANY (ARRAY['created'::text, 'invite'::text, 'staff'::text, 'github'::text, 'gitlab'::text])))
);

CREATE SEQUENCE memberships_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE memberships_id_seq OWNED BY memberships.id;

CREATE TABLE oauth_clients (
    client_id text NOT NULL,
    registration text NOT NULL,
    name text NOT NULL,
    client_uri text,
    redirect_uris text[] NOT NULL,
    secret_hash text,
    metadata_fetched_at timestamp with time zone,
    created_at timestamp with time zone NOT NULL,
    last_connected_at timestamp with time zone,
    CONSTRAINT oauth_clients_registration_check CHECK ((registration = ANY (ARRAY['dynamic'::text, 'metadata_document'::text])))
);

CREATE TABLE oauth_codes (
    code_hash text NOT NULL,
    family_id text NOT NULL,
    client_id text NOT NULL,
    subject text NOT NULL,
    redirect_uri text NOT NULL,
    code_challenge text NOT NULL,
    resource text NOT NULL,
    scope text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    expires_at timestamp with time zone NOT NULL,
    used_at timestamp with time zone
);

CREATE TABLE oauth_families (
    family_id text NOT NULL,
    revoked_at timestamp with time zone
);

CREATE TABLE oauth_tokens (
    id bigint NOT NULL,
    family_id text NOT NULL,
    code_hash text,
    client_id text NOT NULL,
    subject text NOT NULL,
    access_hash text NOT NULL,
    refresh_hash text NOT NULL,
    resource text NOT NULL,
    scope text NOT NULL,
    created_at timestamp with time zone NOT NULL,
    access_expires_at timestamp with time zone NOT NULL,
    refresh_expires_at timestamp with time zone NOT NULL,
    refreshed_at timestamp with time zone,
    revoked_at timestamp with time zone,
    last_used_at timestamp with time zone
);

CREATE SEQUENCE oauth_tokens_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE oauth_tokens_id_seq OWNED BY oauth_tokens.id;

CREATE TABLE organizations (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    slug text NOT NULL,
    name text NOT NULL,
    credits_balance bigint DEFAULT 0 NOT NULL,
    stripe_customer_id text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    plan text DEFAULT 'free'::text NOT NULL,
    stripe_subscription_id text,
    auto_reload_packs integer DEFAULT 4 NOT NULL,
    reload_started_at timestamp with time zone,
    billing_problem text,
    reloads_paused_at timestamp with time zone,
    setup_dismissed_at timestamp with time zone,
    billing_email text,
    stripe_event_at timestamp with time zone,
    CONSTRAINT organizations_auto_reload_packs_check CHECK (((auto_reload_packs >= 0) AND (auto_reload_packs <= 50))),
    CONSTRAINT organizations_plan_check CHECK ((plan = ANY (ARRAY['free'::text, 'team'::text, 'staff'::text])))
);

CREATE SEQUENCE organizations_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE organizations_id_seq OWNED BY organizations.id;

CREATE TABLE pr_comments (
    id bigint NOT NULL,
    project_id bigint NOT NULL,
    pr_number integer NOT NULL,
    forge_comment_id text NOT NULL,
    body_sha256 text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE pr_comments_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE pr_comments_id_seq OWNED BY pr_comments.id;

CREATE TABLE project_tokens (
    id bigint NOT NULL,
    project_id bigint NOT NULL,
    name text NOT NULL,
    token_hash text NOT NULL,
    token_prefix text NOT NULL,
    last_used_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE project_tokens_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE project_tokens_id_seq OWNED BY project_tokens.id;

CREATE TABLE projects (
    id bigint NOT NULL,
    pid uuid NOT NULL,
    organization_id bigint NOT NULL,
    slug text NOT NULL,
    name text NOT NULL,
    default_branch text DEFAULT 'main'::text NOT NULL,
    ci_mode text DEFAULT 'review'::text NOT NULL,
    renderer text DEFAULT 'pdfbox'::text NOT NULL,
    dpi integer DEFAULT 140 NOT NULL,
    threshold double precision DEFAULT 0 NOT NULL,
    ignore_anti_aliasing boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    ignore_rules jsonb DEFAULT '[]'::jsonb NOT NULL,
    forge text,
    repository_url text,
    forge_installation text,
    gallery_enabled boolean DEFAULT true NOT NULL,
    public boolean DEFAULT false NOT NULL,
    forge_webhook_at timestamp with time zone,
    forge_token_enc text,
    repository_public boolean DEFAULT false NOT NULL,
    repository_checked_at timestamp with time zone,
    open_source boolean DEFAULT false NOT NULL,
    open_source_note text,
    open_source_withdrawn boolean DEFAULT false NOT NULL,
    notice text,
    linked_by bigint,
    tokens_can_approve boolean DEFAULT true NOT NULL,
    repository_id text,
    CONSTRAINT projects_ci_mode_check CHECK ((ci_mode = ANY (ARRAY['review'::text, 'strict'::text, 'wait'::text])))
);

CREATE SEQUENCE projects_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE projects_id_seq OWNED BY projects.id;

CREATE TABLE renders (
    id bigint NOT NULL,
    source_fingerprint text NOT NULL,
    renderer text NOT NULL,
    source_blob text NOT NULL,
    state text DEFAULT 'queued'::text NOT NULL,
    attempts integer DEFAULT 0 NOT NULL,
    claimed_at timestamp with time zone,
    pages jsonb DEFAULT '[]'::jsonb NOT NULL,
    error text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    completed_at timestamp with time zone,
    wait_ms bigint,
    render_ms bigint,
    project_id bigint,
    claim_token_hash text,
    CONSTRAINT renders_state_check CHECK ((state = ANY (ARRAY['queued'::text, 'rendering'::text, 'done'::text, 'failed'::text])))
);

CREATE SEQUENCE renders_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE renders_id_seq OWNED BY renders.id;

CREATE TABLE reviews (
    id bigint NOT NULL,
    build_id bigint NOT NULL,
    user_id bigint,
    action text NOT NULL,
    snapshot_ids bigint[] DEFAULT '{}'::bigint[] NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    client_name text,
    agent text,
    source text DEFAULT 'web'::text NOT NULL,
    token_name text,
    note text,
    CONSTRAINT reviews_action_check CHECK ((action = ANY (ARRAY['approve'::text, 'reject'::text, 'variant'::text, 'ignore'::text])))
);

CREATE SEQUENCE reviews_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE reviews_id_seq OWNED BY reviews.id;

CREATE TABLE snapshot_pages (
    id bigint NOT NULL,
    snapshot_id bigint NOT NULL,
    "position" integer NOT NULL,
    op text NOT NULL,
    state text NOT NULL,
    head_index integer,
    base_index integer,
    head_image text,
    base_image text,
    head_text_sha text,
    base_text_sha text,
    diff_id bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT snapshot_pages_op_check CHECK ((op = ANY (ARRAY['unchanged'::text, 'changed'::text, 'inserted'::text, 'removed'::text]))),
    CONSTRAINT snapshot_pages_state_check CHECK ((state = ANY (ARRAY['unchanged'::text, 'changed'::text, 'ignored'::text, 'variant'::text, 'within_threshold'::text])))
);

CREATE SEQUENCE snapshot_pages_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE snapshot_pages_id_seq OWNED BY snapshot_pages.id;

CREATE TABLE snapshots (
    id bigint NOT NULL,
    group_key text DEFAULT ''::text NOT NULL,
    pid uuid NOT NULL,
    build_id bigint NOT NULL,
    name text NOT NULL,
    platform text DEFAULT ''::text NOT NULL,
    kind text NOT NULL,
    source_fingerprint text NOT NULL,
    source_blob text,
    render_id bigint,
    engine text,
    threshold double precision,
    ignore_anti_aliasing boolean,
    meta jsonb DEFAULT '{}'::jsonb NOT NULL,
    state text DEFAULT 'pending'::text NOT NULL,
    base_snapshot_id bigint,
    review text,
    error text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    carried_forward boolean DEFAULT false NOT NULL,
    format text,
    ignore_rules jsonb DEFAULT '{}'::jsonb NOT NULL,
    environment text DEFAULT ''::text NOT NULL,
    matched_environment text,
    baseline_id bigint,
    matches_build_id bigint,
    -- Always false here: true only on effective_snapshots' rows read from the build a group is sourced from.
    sourced boolean DEFAULT false NOT NULL,
    CONSTRAINT snapshots_engine_check CHECK ((engine = ANY (ARRAY['pdfbox'::text, 'mutool'::text]))),
    CONSTRAINT snapshots_kind_check CHECK ((kind = ANY (ARRAY['document'::text, 'image'::text, 'text'::text]))),
    CONSTRAINT snapshots_review_check CHECK ((review = ANY (ARRAY['approved'::text, 'rejected'::text]))),
    CONSTRAINT snapshots_state_check CHECK ((state = ANY (ARRAY['pending'::text, 'unchanged'::text, 'changed'::text, 'added'::text, 'removed'::text, 'ignored'::text, 'failed'::text])))
);

CREATE SEQUENCE snapshots_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE snapshots_id_seq OWNED BY snapshots.id;

CREATE TABLE user_tokens (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    name text NOT NULL,
    token_hash text NOT NULL,
    token_prefix text NOT NULL,
    last_used_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE user_tokens_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE user_tokens_id_seq OWNED BY user_tokens.id;

CREATE TABLE users (
    created_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    updated_at timestamp with time zone DEFAULT CURRENT_TIMESTAMP NOT NULL,
    id bigint NOT NULL,
    pid uuid NOT NULL,
    email character varying NOT NULL,
    password character varying NOT NULL,
    api_key character varying NOT NULL,
    name character varying NOT NULL,
    reset_token character varying,
    reset_sent_at timestamp with time zone,
    email_verification_token character varying,
    email_verification_sent_at timestamp with time zone,
    email_verified_at timestamp with time zone,
    magic_link_token character varying,
    magic_link_expiration timestamp with time zone,
    avatar_url text,
    staff boolean DEFAULT false NOT NULL,
    heard_about_source text,
    heard_about_detail text,
    heard_about_pending boolean DEFAULT false NOT NULL,
    signup_via text,
    signup_notified_at timestamp with time zone,
    email_low_credits boolean DEFAULT true NOT NULL,
    email_receipts boolean DEFAULT true NOT NULL
);

ALTER TABLE users ALTER COLUMN id ADD GENERATED BY DEFAULT AS IDENTITY (
    SEQUENCE NAME users_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);

CREATE TABLE variants (
    id bigint NOT NULL,
    project_id bigint NOT NULL,
    name text NOT NULL,
    platform text DEFAULT ''::text NOT NULL,
    page_index integer DEFAULT 0 NOT NULL,
    image text NOT NULL,
    created_by bigint,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE variants_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE variants_id_seq OWNED BY variants.id;

ALTER TABLE ONLY admin_audit ALTER COLUMN id SET DEFAULT nextval('admin_audit_id_seq'::regclass);

ALTER TABLE ONLY baselines ALTER COLUMN id SET DEFAULT nextval('baselines_id_seq'::regclass);

ALTER TABLE ONLY builds ALTER COLUMN id SET DEFAULT nextval('builds_id_seq'::regclass);

ALTER TABLE ONLY comment_threads ALTER COLUMN id SET DEFAULT nextval('comment_threads_id_seq'::regclass);

ALTER TABLE ONLY comments ALTER COLUMN id SET DEFAULT nextval('comments_id_seq'::regclass);

ALTER TABLE ONLY credit_transactions ALTER COLUMN id SET DEFAULT nextval('credit_transactions_id_seq'::regclass);

ALTER TABLE ONLY device_logins ALTER COLUMN id SET DEFAULT nextval('device_logins_id_seq'::regclass);

ALTER TABLE ONLY diffs ALTER COLUMN id SET DEFAULT nextval('diffs_id_seq'::regclass);

ALTER TABLE ONLY emails ALTER COLUMN id SET DEFAULT nextval('emails_id_seq'::regclass);

ALTER TABLE ONLY feedback ALTER COLUMN id SET DEFAULT nextval('feedback_id_seq'::regclass);

ALTER TABLE ONLY gitlab_instances ALTER COLUMN id SET DEFAULT nextval('gitlab_instances_id_seq'::regclass);

ALTER TABLE ONLY identities ALTER COLUMN id SET DEFAULT nextval('identities_id_seq'::regclass);

ALTER TABLE ONLY ignored_changes ALTER COLUMN id SET DEFAULT nextval('ignored_changes_id_seq'::regclass);

ALTER TABLE ONLY invitations ALTER COLUMN id SET DEFAULT nextval('invitations_id_seq'::regclass);

ALTER TABLE ONLY memberships ALTER COLUMN id SET DEFAULT nextval('memberships_id_seq'::regclass);

ALTER TABLE ONLY oauth_tokens ALTER COLUMN id SET DEFAULT nextval('oauth_tokens_id_seq'::regclass);

ALTER TABLE ONLY organizations ALTER COLUMN id SET DEFAULT nextval('organizations_id_seq'::regclass);

ALTER TABLE ONLY pr_comments ALTER COLUMN id SET DEFAULT nextval('pr_comments_id_seq'::regclass);

ALTER TABLE ONLY project_tokens ALTER COLUMN id SET DEFAULT nextval('project_tokens_id_seq'::regclass);

ALTER TABLE ONLY projects ALTER COLUMN id SET DEFAULT nextval('projects_id_seq'::regclass);

ALTER TABLE ONLY renders ALTER COLUMN id SET DEFAULT nextval('renders_id_seq'::regclass);

ALTER TABLE ONLY reviews ALTER COLUMN id SET DEFAULT nextval('reviews_id_seq'::regclass);

ALTER TABLE ONLY snapshot_pages ALTER COLUMN id SET DEFAULT nextval('snapshot_pages_id_seq'::regclass);

ALTER TABLE ONLY snapshots ALTER COLUMN id SET DEFAULT nextval('snapshots_id_seq'::regclass);

ALTER TABLE ONLY user_tokens ALTER COLUMN id SET DEFAULT nextval('user_tokens_id_seq'::regclass);

ALTER TABLE ONLY variants ALTER COLUMN id SET DEFAULT nextval('variants_id_seq'::regclass);

ALTER TABLE ONLY admin_audit
    ADD CONSTRAINT admin_audit_pkey PRIMARY KEY (id);

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_pkey PRIMARY KEY (id);

ALTER TABLE ONLY blobs
    ADD CONSTRAINT blobs_pkey PRIMARY KEY (sha256);

ALTER TABLE ONLY branch_checks
    ADD CONSTRAINT branch_checks_pkey PRIMARY KEY (project_id, branch);

ALTER TABLE ONLY build_groups
    ADD CONSTRAINT build_groups_pkey PRIMARY KEY (build_id, key);

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_pid_key UNIQUE (pid);

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_pkey PRIMARY KEY (id);

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_project_id_nonce_key UNIQUE (project_id, nonce);

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_project_id_number_key UNIQUE (project_id, number);

ALTER TABLE ONLY comment_threads
    ADD CONSTRAINT comment_threads_pid_key UNIQUE (pid);

ALTER TABLE ONLY comment_threads
    ADD CONSTRAINT comment_threads_pkey PRIMARY KEY (id);

ALTER TABLE ONLY comments
    ADD CONSTRAINT comments_pid_key UNIQUE (pid);

ALTER TABLE ONLY comments
    ADD CONSTRAINT comments_pkey PRIMARY KEY (id);

ALTER TABLE ONLY credit_transactions
    ADD CONSTRAINT credit_transactions_pkey PRIMARY KEY (id);

ALTER TABLE ONLY device_logins
    ADD CONSTRAINT device_logins_device_code_hash_key UNIQUE (device_code_hash);

ALTER TABLE ONLY device_logins
    ADD CONSTRAINT device_logins_pkey PRIMARY KEY (id);

ALTER TABLE ONLY device_logins
    ADD CONSTRAINT device_logins_user_code_key UNIQUE (user_code);

ALTER TABLE ONLY diffs
    ADD CONSTRAINT diffs_base_image_head_image_options_key_key UNIQUE (base_image, head_image, options_key);

ALTER TABLE ONLY diffs
    ADD CONSTRAINT diffs_pkey PRIMARY KEY (id);

ALTER TABLE ONLY emails
    ADD CONSTRAINT emails_dedupe_key_key UNIQUE (dedupe_key);

ALTER TABLE ONLY emails
    ADD CONSTRAINT emails_pkey PRIMARY KEY (id);

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_account_idempotency_key_key UNIQUE (account, idempotency_key);

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_pid_key UNIQUE (pid);

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_pkey PRIMARY KEY (id);

ALTER TABLE ONLY gitlab_instances
    ADD CONSTRAINT gitlab_instances_organization_id_base_url_key UNIQUE (organization_id, base_url);

ALTER TABLE ONLY gitlab_instances
    ADD CONSTRAINT gitlab_instances_pid_key UNIQUE (pid);

ALTER TABLE ONLY gitlab_instances
    ADD CONSTRAINT gitlab_instances_pkey PRIMARY KEY (id);

ALTER TABLE ONLY identities
    ADD CONSTRAINT identities_forge_site_user UNIQUE (forge, site, forge_user_id);

ALTER TABLE ONLY identities
    ADD CONSTRAINT identities_pkey PRIMARY KEY (id);

ALTER TABLE ONLY ignored_changes
    ADD CONSTRAINT ignored_changes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY ignored_changes
    ADD CONSTRAINT ignored_changes_project_id_name_platform_fingerprint_key UNIQUE (project_id, name, platform, fingerprint);

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_pid_key UNIQUE (pid);

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY memberships
    ADD CONSTRAINT memberships_organization_id_user_id_key UNIQUE (organization_id, user_id);

ALTER TABLE ONLY memberships
    ADD CONSTRAINT memberships_pkey PRIMARY KEY (id);

ALTER TABLE ONLY oauth_clients
    ADD CONSTRAINT oauth_clients_pkey PRIMARY KEY (client_id);

ALTER TABLE ONLY oauth_codes
    ADD CONSTRAINT oauth_codes_pkey PRIMARY KEY (code_hash);

ALTER TABLE ONLY oauth_families
    ADD CONSTRAINT oauth_families_pkey PRIMARY KEY (family_id);

ALTER TABLE ONLY oauth_tokens
    ADD CONSTRAINT oauth_tokens_access_hash_key UNIQUE (access_hash);

ALTER TABLE ONLY oauth_tokens
    ADD CONSTRAINT oauth_tokens_pkey PRIMARY KEY (id);

ALTER TABLE ONLY oauth_tokens
    ADD CONSTRAINT oauth_tokens_refresh_hash_key UNIQUE (refresh_hash);

ALTER TABLE ONLY organizations
    ADD CONSTRAINT organizations_pid_key UNIQUE (pid);

ALTER TABLE ONLY organizations
    ADD CONSTRAINT organizations_pkey PRIMARY KEY (id);

ALTER TABLE ONLY organizations
    ADD CONSTRAINT organizations_slug_key UNIQUE (slug);

ALTER TABLE ONLY pr_comments
    ADD CONSTRAINT pr_comments_pkey PRIMARY KEY (id);

ALTER TABLE ONLY pr_comments
    ADD CONSTRAINT pr_comments_project_id_pr_number_key UNIQUE (project_id, pr_number);

ALTER TABLE ONLY project_tokens
    ADD CONSTRAINT project_tokens_pkey PRIMARY KEY (id);

ALTER TABLE ONLY project_tokens
    ADD CONSTRAINT project_tokens_token_hash_key UNIQUE (token_hash);

ALTER TABLE ONLY projects
    ADD CONSTRAINT projects_organization_id_slug_key UNIQUE (organization_id, slug);

ALTER TABLE ONLY projects
    ADD CONSTRAINT projects_pid_key UNIQUE (pid);

ALTER TABLE ONLY projects
    ADD CONSTRAINT projects_pkey PRIMARY KEY (id);

ALTER TABLE ONLY renders
    ADD CONSTRAINT renders_pkey PRIMARY KEY (id);

ALTER TABLE ONLY renders
    ADD CONSTRAINT renders_project_source_renderer UNIQUE (project_id, source_fingerprint, renderer);

ALTER TABLE ONLY reviews
    ADD CONSTRAINT reviews_pkey PRIMARY KEY (id);

ALTER TABLE ONLY snapshot_pages
    ADD CONSTRAINT snapshot_pages_pkey PRIMARY KEY (id);

ALTER TABLE ONLY snapshot_pages
    ADD CONSTRAINT snapshot_pages_snapshot_id_position_key UNIQUE (snapshot_id, "position");

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_build_id_name_platform_key UNIQUE (build_id, name, platform);

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_pid_key UNIQUE (pid);

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_pkey PRIMARY KEY (id);

ALTER TABLE ONLY user_tokens
    ADD CONSTRAINT user_tokens_pkey PRIMARY KEY (id);

ALTER TABLE ONLY user_tokens
    ADD CONSTRAINT user_tokens_token_hash_key UNIQUE (token_hash);

ALTER TABLE ONLY users
    ADD CONSTRAINT users_api_key_key UNIQUE (api_key);

ALTER TABLE ONLY users
    ADD CONSTRAINT users_email_key UNIQUE (email);

ALTER TABLE ONLY users
    ADD CONSTRAINT users_pkey PRIMARY KEY (id);

ALTER TABLE ONLY variants
    ADD CONSTRAINT variants_pkey PRIMARY KEY (id);

ALTER TABLE ONLY variants
    ADD CONSTRAINT variants_project_id_name_platform_page_index_image_key UNIQUE (project_id, name, platform, page_index, image);

CREATE INDEX admin_audit_created ON admin_audit USING btree (created_at DESC);

CREATE INDEX baselines_by_branch ON baselines USING btree (project_id, build_name, branch, name, platform, environment, id DESC);

CREATE INDEX baselines_by_commit ON baselines USING btree (project_id, build_name, commit_sha);

CREATE INDEX builds_project_branch ON builds USING btree (project_id, branch, id DESC);

CREATE INDEX builds_project_commit ON builds USING btree (project_id, commit_sha);

CREATE INDEX comment_threads_open ON comment_threads USING btree (project_id, branch, snapshot_name, platform) WHERE (resolved_at IS NULL);

CREATE INDEX comments_thread ON comments USING btree (thread_id, id);

CREATE INDEX credit_transactions_org ON credit_transactions USING btree (organization_id, id DESC);

CREATE INDEX credit_transactions_org_created ON credit_transactions USING btree (organization_id, created_at);

CREATE INDEX credit_transactions_project ON credit_transactions USING btree (project_id, created_at);

CREATE UNIQUE INDEX credit_transactions_purchase_once ON credit_transactions USING btree (organization_id, reference) WHERE (kind = 'purchase'::text);

CREATE INDEX emails_failed ON emails USING btree (id) WHERE ((state = 'failed'::text) AND (dismissed_at IS NULL));

CREATE INDEX emails_organization ON emails USING btree (organization_id, created_at);

CREATE INDEX emails_pending ON emails USING btree (created_at) WHERE (state = 'pending'::text);

CREATE INDEX feedback_account_created ON feedback USING btree (account, created_at);

CREATE INDEX feedback_unnotified ON feedback USING btree (created_at) WHERE (notified_at IS NULL);

CREATE INDEX gitlab_instances_base_url ON gitlab_instances USING btree (base_url);

CREATE INDEX identities_forge_login ON identities USING btree (forge, lower(login));

CREATE INDEX identities_user_id ON identities USING btree (user_id);

CREATE INDEX invitations_for_user ON invitations USING btree (for_user_id) WHERE (accepted_at IS NULL);

CREATE UNIQUE INDEX invitations_pending_email ON invitations USING btree (organization_id, lower(email)) WHERE ((accepted_at IS NULL) AND (email IS NOT NULL));

CREATE UNIQUE INDEX invitations_pending_login ON invitations USING btree (organization_id, forge, lower(login)) WHERE ((accepted_at IS NULL) AND (login IS NOT NULL));

CREATE INDEX oauth_codes_expires ON oauth_codes USING btree (expires_at);

CREATE INDEX oauth_codes_subject ON oauth_codes USING btree (subject, client_id);

CREATE INDEX oauth_tokens_code ON oauth_tokens USING btree (code_hash) WHERE (code_hash IS NOT NULL);

CREATE INDEX oauth_tokens_family ON oauth_tokens USING btree (family_id);

CREATE INDEX oauth_tokens_refresh_expires ON oauth_tokens USING btree (refresh_expires_at);

CREATE INDEX oauth_tokens_subject ON oauth_tokens USING btree (subject, client_id);

CREATE UNIQUE INDEX organizations_stripe_customer_id ON organizations USING btree (stripe_customer_id) WHERE (stripe_customer_id IS NOT NULL);

CREATE INDEX projects_forge_repository_id ON projects USING btree (forge, repository_id) WHERE (repository_id IS NOT NULL);

CREATE INDEX projects_repository ON projects USING btree (forge, lower(repository_url));

CREATE INDEX renders_by_completed_at ON renders USING btree (completed_at) WHERE (completed_at IS NOT NULL);

CREATE INDEX renders_queue ON renders USING btree (state, id) WHERE (state = ANY (ARRAY['queued'::text, 'rendering'::text]));

CREATE INDEX user_tokens_user_id ON user_tokens USING btree (user_id);

ALTER TABLE ONLY admin_audit
    ADD CONSTRAINT admin_audit_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_approved_by_fkey FOREIGN KEY (approved_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_build_id_fkey FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE CASCADE;

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_review_id_fkey FOREIGN KEY (review_id) REFERENCES reviews(id) ON DELETE SET NULL;

ALTER TABLE ONLY baselines
    ADD CONSTRAINT baselines_snapshot_id_fkey FOREIGN KEY (snapshot_id) REFERENCES snapshots(id) ON DELETE CASCADE;

ALTER TABLE ONLY branch_checks
    ADD CONSTRAINT branch_checks_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY build_groups
    ADD CONSTRAINT build_groups_build_id_fkey FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE CASCADE;

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_base_build_id_fkey FOREIGN KEY (base_build_id) REFERENCES builds(id) ON DELETE SET NULL;

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_created_by_user_id_fkey FOREIGN KEY (created_by_user_id) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_manifest_same_as_build_id_fkey FOREIGN KEY (manifest_same_as_build_id) REFERENCES builds(id) ON DELETE SET NULL;

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY builds
    ADD CONSTRAINT builds_superseded_by_build_id_fkey FOREIGN KEY (superseded_by_build_id) REFERENCES builds(id) ON DELETE SET NULL;

ALTER TABLE ONLY comment_threads
    ADD CONSTRAINT comment_threads_build_id_fkey FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE SET NULL;

ALTER TABLE ONLY comment_threads
    ADD CONSTRAINT comment_threads_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY comment_threads
    ADD CONSTRAINT comment_threads_resolved_by_fkey FOREIGN KEY (resolved_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY comments
    ADD CONSTRAINT comments_thread_id_fkey FOREIGN KEY (thread_id) REFERENCES comment_threads(id) ON DELETE CASCADE;

ALTER TABLE ONLY comments
    ADD CONSTRAINT comments_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY credit_transactions
    ADD CONSTRAINT credit_transactions_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY credit_transactions
    ADD CONSTRAINT credit_transactions_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE SET NULL;

ALTER TABLE ONLY device_logins
    ADD CONSTRAINT device_logins_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY diffs
    ADD CONSTRAINT diffs_overlay_blob_fkey FOREIGN KEY (overlay_blob) REFERENCES blobs(sha256);

ALTER TABLE ONLY emails
    ADD CONSTRAINT emails_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY emails
    ADD CONSTRAINT emails_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_handled_by_fkey FOREIGN KEY (handled_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE SET NULL;

ALTER TABLE ONLY feedback
    ADD CONSTRAINT feedback_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY gitlab_instances
    ADD CONSTRAINT gitlab_instances_created_by_fkey FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY gitlab_instances
    ADD CONSTRAINT gitlab_instances_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY identities
    ADD CONSTRAINT identities_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY ignored_changes
    ADD CONSTRAINT ignored_changes_created_by_fkey FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY ignored_changes
    ADD CONSTRAINT ignored_changes_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_accepted_by_fkey FOREIGN KEY (accepted_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_for_user_id_fkey FOREIGN KEY (for_user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_invited_by_fkey FOREIGN KEY (invited_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY invitations
    ADD CONSTRAINT invitations_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY memberships
    ADD CONSTRAINT memberships_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY memberships
    ADD CONSTRAINT memberships_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY oauth_codes
    ADD CONSTRAINT oauth_codes_client_id_fkey FOREIGN KEY (client_id) REFERENCES oauth_clients(client_id) ON DELETE CASCADE;

ALTER TABLE ONLY oauth_tokens
    ADD CONSTRAINT oauth_tokens_client_id_fkey FOREIGN KEY (client_id) REFERENCES oauth_clients(client_id) ON DELETE CASCADE;

ALTER TABLE ONLY pr_comments
    ADD CONSTRAINT pr_comments_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY project_tokens
    ADD CONSTRAINT project_tokens_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE ONLY projects
    ADD CONSTRAINT projects_linked_by_fkey FOREIGN KEY (linked_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY projects
    ADD CONSTRAINT projects_organization_id_fkey FOREIGN KEY (organization_id) REFERENCES organizations(id) ON DELETE CASCADE;

ALTER TABLE ONLY renders
    ADD CONSTRAINT renders_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE SET NULL;

ALTER TABLE ONLY renders
    ADD CONSTRAINT renders_source_blob_fkey FOREIGN KEY (source_blob) REFERENCES blobs(sha256);

ALTER TABLE ONLY reviews
    ADD CONSTRAINT reviews_build_id_fkey FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE CASCADE;

ALTER TABLE ONLY reviews
    ADD CONSTRAINT reviews_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY snapshot_pages
    ADD CONSTRAINT snapshot_pages_diff_id_fkey FOREIGN KEY (diff_id) REFERENCES diffs(id);

ALTER TABLE ONLY snapshot_pages
    ADD CONSTRAINT snapshot_pages_snapshot_id_fkey FOREIGN KEY (snapshot_id) REFERENCES snapshots(id) ON DELETE CASCADE;

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_base_snapshot_id_fkey FOREIGN KEY (base_snapshot_id) REFERENCES snapshots(id) ON DELETE SET NULL;

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_baseline_id_fkey FOREIGN KEY (baseline_id) REFERENCES baselines(id) ON DELETE SET NULL;

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_build_id_fkey FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE CASCADE;

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_matches_build_id_fkey FOREIGN KEY (matches_build_id) REFERENCES builds(id) ON DELETE SET NULL;

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_render_id_fkey FOREIGN KEY (render_id) REFERENCES renders(id);

ALTER TABLE ONLY snapshots
    ADD CONSTRAINT snapshots_source_blob_fkey FOREIGN KEY (source_blob) REFERENCES blobs(sha256);

ALTER TABLE ONLY user_tokens
    ADD CONSTRAINT user_tokens_user_id_fkey FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE;

ALTER TABLE ONLY variants
    ADD CONSTRAINT variants_created_by_fkey FOREIGN KEY (created_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE ONLY variants
    ADD CONSTRAINT variants_project_id_fkey FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE;

-- Text by content (page text and normalized text): deduplicated, compressed with lz4 when stored out of line.
CREATE TABLE texts (
    sha256 text PRIMARY KEY,
    body text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);
ALTER TABLE texts ALTER COLUMN body SET COMPRESSION lz4;

-- A group a build doesn't hold itself is read from the build that does (always the final holder: one hop).
ALTER TABLE ONLY build_groups
    ADD CONSTRAINT build_groups_source_build_id_fkey FOREIGN KEY (source_build_id) REFERENCES builds(id);
CREATE INDEX build_groups_source_idx ON build_groups USING btree (source_build_id) WHERE source_build_id IS NOT NULL;
CREATE INDEX snapshots_build_group_idx ON snapshots USING btree (build_id, group_key);

-- Hot paths and foreign keys (every delete of a parent row checks these columns).
CREATE INDEX snapshots_render_idx ON snapshots USING btree (render_id) WHERE render_id IS NOT NULL;
CREATE INDEX snapshots_source_blob_idx ON snapshots USING btree (source_blob) WHERE source_blob IS NOT NULL;
CREATE INDEX snapshots_base_snapshot_idx ON snapshots USING btree (base_snapshot_id) WHERE base_snapshot_id IS NOT NULL;
CREATE INDEX snapshots_baseline_idx ON snapshots USING btree (baseline_id) WHERE baseline_id IS NOT NULL;
CREATE INDEX snapshots_matches_build_idx ON snapshots USING btree (matches_build_id) WHERE matches_build_id IS NOT NULL;
CREATE INDEX snapshot_pages_diff_idx ON snapshot_pages USING btree (diff_id) WHERE diff_id IS NOT NULL;
CREATE INDEX renders_source_blob_idx ON renders USING btree (source_blob) WHERE source_blob IS NOT NULL;
CREATE INDEX renders_rendering_by_project ON renders USING btree (project_id) WHERE state = 'rendering';
CREATE INDEX diffs_overlay_blob_idx ON diffs USING btree (overlay_blob) WHERE overlay_blob IS NOT NULL;
CREATE INDEX baselines_snapshot_idx ON baselines USING btree (snapshot_id) WHERE snapshot_id IS NOT NULL;
CREATE INDEX baselines_build_idx ON baselines USING btree (build_id);
CREATE INDEX baselines_by_name ON baselines USING btree (project_id, build_name, name, platform, environment, branch, id DESC);
CREATE INDEX baselines_branch_since ON baselines USING btree (project_id, build_name, branch, build_id);
CREATE INDEX reviews_build_idx ON reviews USING btree (build_id, id DESC);
CREATE INDEX comment_threads_build_idx ON comment_threads USING btree (build_id) WHERE build_id IS NOT NULL;
CREATE INDEX builds_base_build_idx ON builds USING btree (base_build_id) WHERE base_build_id IS NOT NULL;
CREATE INDEX builds_superseded_by_idx ON builds USING btree (superseded_by_build_id) WHERE superseded_by_build_id IS NOT NULL;
CREATE INDEX builds_manifest_same_as_idx ON builds USING btree (manifest_same_as_build_id) WHERE manifest_same_as_build_id IS NOT NULL;
CREATE INDEX builds_pending_review ON builds USING btree (project_id, id DESC) WHERE review_state = 'pending';
CREATE INDEX builds_active ON builds USING btree (state) WHERE state IN ('receiving', 'processing');
CREATE INDEX builds_pull_request ON builds USING btree (project_id, pr_number, id DESC) WHERE pr_number IS NOT NULL;
-- Retention and GC scan by age.
CREATE INDEX builds_created_brin ON builds USING brin (created_at);
CREATE INDEX blobs_created_brin ON blobs USING brin (created_at);
CREATE INDEX renders_created_brin ON renders USING brin (created_at);
CREATE INDEX texts_created_brin ON texts USING brin (created_at);

-- Every snapshot of a build: its own rows, and the rows of the groups it takes from another build, under its own
-- build id. Everything that reads a finished build's snapshots reads this.
CREATE VIEW effective_snapshots AS
  SELECT
    s.id,
    s.group_key,
    s.pid,
    s.build_id,
    s.name,
    s.platform,
    s.kind,
    s.source_fingerprint,
    s.source_blob,
    s.render_id,
    s.engine,
    s.threshold,
    s.ignore_anti_aliasing,
    s.meta,
    s.state,
    s.base_snapshot_id,
    s.review,
    s.error,
    s.created_at,
    s.updated_at,
    s.carried_forward,
    s.format,
    s.ignore_rules,
    s.environment,
    s.matched_environment,
    s.baseline_id,
    s.matches_build_id,
    s.sourced
  FROM snapshots s
  UNION ALL
  -- A sourced group's rows hold the same content as this build's would have: unchanged, compared with themselves.
  SELECT
    s.id,
    s.group_key,
    s.pid,
    g.build_id AS build_id,
    s.name,
    s.platform,
    s.kind,
    s.source_fingerprint,
    s.source_blob,
    s.render_id,
    s.engine,
    s.threshold,
    s.ignore_anti_aliasing,
    s.meta,
    'unchanged'::text AS state,
    s.id AS base_snapshot_id,
    NULL::text AS review,
    NULL::text AS error,
    s.created_at,
    s.updated_at,
    true AS carried_forward,
    s.format,
    s.ignore_rules,
    s.environment,
    NULL::text AS matched_environment,
    NULL::bigint AS baseline_id,
    NULL::bigint AS matches_build_id,
    true AS sourced
  FROM build_groups g
  JOIN snapshots s ON s.build_id = g.source_build_id AND s.group_key = g.key
  -- A build's visualci.yml item is its own: never read from another build.
  WHERE g.source_build_id IS NOT NULL AND s.platform <> 'visualci';
