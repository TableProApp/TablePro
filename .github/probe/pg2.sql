select version();
create table t(id int primary key, a int not null, b int not null, c int, note text);
create unique index i_a on t(a);
alter table t replica identity using index i_a;
create publication p for table t;
insert into t values (1, 1, 1, 1, 'x');
select attname from pg_attribute where attrelid = 'pg_catalog.pg_index'::regclass and attname = 'indisreplident';
-- today: the identity is gone
begin; drop index i_a; create unique index i_a on t(a, b); commit;
select c.relreplident, i.indexrelid::regclass, i.indisreplident from pg_class c join pg_index i on i.indrelid = c.oid where c.relname = 't';
update t set note = 'y';
-- kept
begin; drop index i_a; create unique index i_a on t(a, b); alter table only public.t replica identity using index i_a; commit;
update t set note = 'z';
select c.relreplident, i.indexrelid::regclass, i.indisreplident from pg_class c join pg_index i on i.indrelid = c.oid where c.relname = 't';
-- renamed, in one save
begin; drop index i_a; create unique index "I b" on t(b, a) ; alter table only public.t replica identity using index "I b"; commit;
-- what can't be one
begin; create unique index n1 on t(c); alter table only t replica identity using index n1; rollback;
begin; create index n2 on t(a); alter table only t replica identity using index n2; rollback;
begin; create unique index n3 on t(a) where b > 0; alter table only t replica identity using index n3; rollback;
begin; create unique index n4 on t((a + 1)); alter table only t replica identity using index n4; rollback;
begin; create unique index n6 on t(a desc nulls last); alter table only t replica identity using index n6; rollback;
begin; create unique index n5 on t(a) include (c); alter table only t replica identity using index n5; rollback;
begin; alter table t alter column c set not null; create unique index n7 on t(c); alter table only t replica identity using index n7; rollback;
-- a failed one leaves the old one
begin; drop index "I b"; create unique index "I b" on t(c); alter table only t replica identity using index "I b"; commit;
select c.relreplident, i.indexrelid::regclass, i.indisreplident from pg_class c join pg_index i on i.indrelid = c.oid where c.relname = 't';
-- partitions
create table m(id int not null, d int not null) partition by range (d);
create table m1 partition of m for values from (0) to (10);
create unique index m_i on m(id, d);
alter table only m replica identity using index m_i;
alter table only m1 replica identity using index m1_id_d_idx;
with recursive tree(root, oid) as (
  select i.indexrelid, i.indexrelid from pg_index i where i.indrelid = 'm'::regclass
  union all select tree.root, h.inhrelid from tree join pg_inherits h on h.inhparent = tree.oid
)
select root.relname, c.relname, tree.oid = tree.root as own from tree
join pg_index i on i.indexrelid = tree.oid and i.indisreplident
join pg_class c on c.oid = i.indrelid and c.relreplident = 'i'
join pg_class root on root.oid = tree.root;
\pset null NULL
set search_path = pg_catalog;
SELECT 1 FROM pg_catalog.pg_attribute
            WHERE attrelid = 'pg_catalog.pg_index'::pg_catalog.regclass AND attname = 'indisreplident';
WITH RECURSIVE tree(root, member) AS (
                SELECT i.indexrelid, i.indexrelid
                FROM pg_catalog.pg_index i
                JOIN pg_catalog.pg_class c ON c.oid = i.indrelid
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE n.nspname = 'public'
                  AND c.relname = 't'
                UNION ALL
                SELECT tree.root, h.inhrelid
                FROM tree
                JOIN pg_catalog.pg_inherits h ON h.inhparent = tree.member
            )
            SELECT r.relname, n.nspname, c.relname, CASE WHEN tree.root = tree.member THEN 'own' ELSE 'partition' END
            FROM tree
            JOIN pg_catalog.pg_index i ON i.indexrelid = tree.member AND i.indisreplident
            JOIN pg_catalog.pg_class c ON c.oid = i.indrelid AND c.relreplident = 'i'
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_class r ON r.oid = tree.root
            ORDER BY 4, 1, 2, 3;
SELECT a.attname
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = 'public'
              AND c.relname = 't'
              AND a.attnum > 0 AND NOT a.attisdropped AND a.attnotnull;
SELECT 1 FROM pg_catalog.pg_attribute
            WHERE attrelid = 'pg_catalog.pg_index'::pg_catalog.regclass AND attname = 'indisreplident';
WITH RECURSIVE tree(root, member) AS (
                SELECT i.indexrelid, i.indexrelid
                FROM pg_catalog.pg_index i
                JOIN pg_catalog.pg_class c ON c.oid = i.indrelid
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                WHERE n.nspname = 'public'
                  AND c.relname = 'm'
                UNION ALL
                SELECT tree.root, h.inhrelid
                FROM tree
                JOIN pg_catalog.pg_inherits h ON h.inhparent = tree.member
            )
            SELECT r.relname, n.nspname, c.relname, CASE WHEN tree.root = tree.member THEN 'own' ELSE 'partition' END
            FROM tree
            JOIN pg_catalog.pg_index i ON i.indexrelid = tree.member AND i.indisreplident
            JOIN pg_catalog.pg_class c ON c.oid = i.indrelid AND c.relreplident = 'i'
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_class r ON r.oid = tree.root
            ORDER BY 4, 1, 2, 3;
SELECT a.attname
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = 'public'
              AND c.relname = 'm'
              AND a.attnum > 0 AND NOT a.attisdropped AND a.attnotnull;
