create table repositories (
  id uuid primary key,
  organization_id text not null,
  name text not null,
  enrolled_at timestamptz not null default now()
);
create table locks (
  -- One grant: locking a path again gives its row a new id.
  id uuid primary key,
  organization_id text not null,
  repository_id uuid not null references repositories(id),
  path text not null,
  path_key text collate "C" not null,
  owner_oid uuid not null,
  owner_name text not null,
  note text,
  created_at timestamptz not null default now(),
  confirmed_at timestamptz not null default now(),
  unique (repository_id, path_key)
);
create index locks_owner on locks (repository_id, owner_oid);
create table audit_events (
  id bigint generated always as identity primary key,
  organization_id text not null,
  repository_id uuid not null references repositories(id),
  kind text not null check (kind in ('lock','unlock','force_unlock')),
  path text not null,
  path_key text collate "C" not null,
  actor_oid uuid not null,
  actor_name text not null,
  previous_owner_oid uuid,
  previous_owner_name text,
  reason text,
  created_at timestamptz not null default now()
);
create index audit_repo on audit_events (repository_id, id desc);
