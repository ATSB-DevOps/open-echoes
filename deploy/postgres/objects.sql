-- Everything that anybody made in this database, one line each, whatever its kind: deploy/restore.sh replaces only a database in which this is
-- exactly what is in objects.txt, or nothing. It looks at every catalogue of the server that has numbers for its rows, so a kind that nobody
-- thought of is there as well: what the server brought along has a number below 16384. Only of a large object may people choose the number.
-- Not listed: what the server itself makes and removes together with something that is listed (deptype i: the types of tables, triggers of foreign
-- keys, indexes of keys; storage for long values), constraints "not null", which only newer servers list (they stand with the columns), and what
-- a session has for itself (pg_temp). What is inside a function, a view or a rule is not compared, only that it is there.
select what from (
with found as (
  select case when c.relname = 'pg_largeobject_metadata' then 'pg_largeobject'::regclass else c.oid end as class, (regexp_matches(query_to_xml(format('select oid from pg_catalog.%I where oid >= %s', c.relname, case when c.relname = 'pg_largeobject_metadata' then 0 else 16384 end), false, false, '')::text, '<oid>(\d+)</oid>', 'g'))[1]::oid as id
  from pg_class c where c.relnamespace = 'pg_catalog'::regnamespace and c.relkind = 'r' and not c.relisshared
    and exists (select from pg_attribute where attrelid = c.oid and attname = 'oid')
  union all select 'pg_subscription'::regclass, oid from pg_subscription where subdbid = (select oid from pg_database where datname = current_database())
), named as (
  select f.class, f.id, i.type, i.schema, i.identity from found f, lateral pg_identify_object(f.class, f.id, 0) i where f.class <> 'pg_enum'::regclass
  union all select f.class, f.id, 'value', null, format('%s %L', e.enumtypid::regtype, e.enumlabel) from found f join pg_enum e on f.class = 'pg_enum'::regclass and e.oid = f.id
)
select coalesce(n.type, n.class::regclass::text) || ' ' || coalesce(n.identity, n.id::text) || coalesce(' of ' || (
    select r.rolname from pg_shdepend d join pg_roles r on r.oid = d.refobjid
    where d.dbid = (select oid from pg_database where datname = current_database()) and d.classid = n.class and d.objid = n.id and d.deptype = 'o' and d.refclassid = 'pg_authid'::regclass), '') as what
from named n
where not exists (select from pg_depend d where d.classid = n.class and d.objid = n.id and d.objsubid = 0 and d.deptype = 'i')
  and coalesce(n.schema, '') !~ '^pg_(toast|temp)' and not (n.class = 'pg_namespace'::regclass and n.identity ~ '^pg_(toast_)?temp')
  and not exists (select from pg_constraint c where n.class = 'pg_constraint'::regclass and c.oid = n.id and c.contype = 'n')
union all
select format('column %I.%I.%I %s%s', c.relnamespace::regnamespace::text, c.relname, a.attname, format_type(a.atttypid, a.atttypmod), case when a.attnotnull then ' not null' else '' end)
from pg_attribute a join pg_class c on c.oid = a.attrelid
where c.oid >= 16384 and c.relkind in ('r', 'p', 'v', 'm', 'f', 'c') and a.attnum > 0 and not a.attisdropped and not pg_is_other_temp_schema(c.relnamespace) and c.relnamespace <> pg_my_temp_schema()
) everything order by what collate "C"
