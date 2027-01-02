select version();
create table t(id int primary key, a int, b int, c varchar(50));
alter table t add index i_c (a) comment 'it''s a \\ one', add index i_d (b desc);
alter table t add index i_h (b) comment 'hidden one' invisible;
alter table t add index i_g (b) comment 'ignored one' ignored;
alter table t add index i_h2 (c(10)) using btree invisible;
alter table t add index i_g2 (c(10)) using btree ignored;
SELECT
            TABLE_NAME, INDEX_NAME, COLUMN_NAME,
            CAST(NON_UNIQUE AS CHAR), INDEX_TYPE, CAST(SUB_PART AS CHAR),
            COLLATION, EXPRESSION, INDEX_COMMENT, IS_VISIBLE
        FROM INFORMATION_SCHEMA.STATISTICS
        WHERE TABLE_SCHEMA = 'shop'
        ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX;
