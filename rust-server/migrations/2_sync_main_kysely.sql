-- sqlx incremental v2: upstream Kysely delta (see migrations/baseline_lock.json incremental[]).
-- Idempotent where practical for bridge / partial states.

-- ---------------------------------------------------------------------------
-- migration_overrides (fused baseline omitted; required by later steps)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS "migration_overrides" (
    "name" character varying NOT NULL,
    "value" jsonb NOT NULL,
    CONSTRAINT "migration_overrides_pkey" PRIMARY KEY ("name")
);

-- ---------------------------------------------------------------------------
-- 1789419229196-ConvertUserOAuthIdEmptyStringToNull
-- ---------------------------------------------------------------------------

ALTER TABLE "user" ALTER COLUMN "oauthId" DROP NOT NULL;
ALTER TABLE "user" ALTER COLUMN "oauthId" SET DEFAULT NULL;
UPDATE "user" SET "oauthId" = NULL WHERE "oauthId" = '';

-- ---------------------------------------------------------------------------
-- 1790587508209-RenameGeoNamesCountries
-- ---------------------------------------------------------------------------

WITH renames ("old", "new") AS (
    VALUES
        ('Åland Islands', 'Aland Islands'),
        ('Bonaire, Sint Eustatius and Saba', 'Bonaire, Saint Eustatius and Saba'),
        ('Brunei Darussalam', 'Brunei'),
        ('Cape Verde', 'Cabo Verde'),
        ('Cocos (Keeling) Islands', 'Cocos Islands'),
        ('Cote d''Ivoire', 'Ivory Coast'),
        ('Cote D''Ivoire', 'Ivory Coast'),
        ('Curaçao', 'Curacao'),
        ('Czech Republic', 'Czechia'),
        ('Falkland Islands (Malvinas)', 'Falkland Islands'),
        ('Holy See (Vatican City State)', 'Vatican'),
        ('Islamic Republic of Iran', 'Iran'),
        ('Lao People''s Democratic Republic', 'Laos'),
        ('Micronesia, Federated States of', 'Micronesia'),
        ('Moldova, Republic of', 'Moldova'),
        ('Netherlands', 'The Netherlands'),
        ('People''s Republic of China', 'China'),
        ('Republic of The Gambia', 'Gambia'),
        ('Russian Federation', 'Russia'),
        ('Saint Barthélemy', 'Saint Barthelemy'),
        ('Saint Martin (French part)', 'Saint Martin'),
        ('Sint Maarten (Dutch part)', 'Sint Maarten'),
        ('State of Palestine', 'Palestinian Territory'),
        ('Syrian Arab Republic', 'Syria'),
        ('Taiwan, Province of China', 'Taiwan'),
        ('The Republic of North Macedonia', 'North Macedonia'),
        ('Timor-Leste', 'Timor Leste'),
        ('Türkiye', 'Turkey'),
        ('United Republic of Tanzania', 'Tanzania'),
        ('United States of America', 'United States'),
        ('Virgin Islands, British', 'British Virgin Islands'),
        ('Virgin Islands, U.S.', 'U.S. Virgin Islands')
),
exif AS (
    UPDATE "asset_exif"
    SET "country" = renames."new"
    FROM renames
    WHERE "country" = renames."old"
)
UPDATE "workflow_step"
SET "config" = jsonb_set("config", '{region,country}', to_jsonb(renames."new"))
FROM renames
WHERE "config"->'region'->>'country' = renames."old";

-- ---------------------------------------------------------------------------
-- 1790616293884-PersonSharing
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION person_delete_shares()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM person_user
    USING deleted_rows
    WHERE person_user."personGroupId" = deleted_rows."personGroupId"
      AND person_user."sharedWithId" = deleted_rows."ownerId";
    RETURN NULL;
END
$$;

DO $$
BEGIN
    CREATE TYPE "person_user_role_enum" AS ENUM ('read', 'write', 'admin');
EXCEPTION
    WHEN duplicate_object THEN NULL;
END
$$;

DROP TRIGGER IF EXISTS "person_delete_shares" ON "person";
CREATE OR REPLACE TRIGGER "person_delete_shares"
    AFTER DELETE ON "person"
    REFERENCING OLD TABLE AS "deleted_rows"
    FOR EACH STATEMENT
    EXECUTE FUNCTION person_delete_shares();

CREATE TABLE IF NOT EXISTS "person_user" (
    "personGroupId" uuid NOT NULL,
    "sharedById" uuid NOT NULL,
    "sharedWithId" uuid NOT NULL,
    "role" person_user_role_enum NOT NULL,
    "createdAt" timestamp with time zone NOT NULL DEFAULT now(),
    "updatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    "updateId" uuid NOT NULL DEFAULT immich_uuid_v7(),
    CONSTRAINT "person_user_sharedWithId_fkey" FOREIGN KEY ("sharedWithId") REFERENCES "user" ("id") ON UPDATE CASCADE ON DELETE CASCADE,
    CONSTRAINT "person_user_sharedById_personGroupId_fkey" FOREIGN KEY ("sharedById", "personGroupId") REFERENCES "person" ("ownerId", "personGroupId") ON UPDATE CASCADE ON DELETE CASCADE,
    CONSTRAINT "person_user_pkey" PRIMARY KEY ("personGroupId", "sharedById", "sharedWithId")
);

CREATE INDEX IF NOT EXISTS "person_user_sharedById_personGroupId_idx" ON "person_user" ("sharedById", "personGroupId");
CREATE INDEX IF NOT EXISTS "person_user_sharedWithId_idx" ON "person_user" ("sharedWithId");
CREATE INDEX IF NOT EXISTS "person_user_updateId_idx" ON "person_user" ("updateId");

CREATE OR REPLACE FUNCTION person_user_after_insert()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    INSERT INTO person ("ownerId", "personGroupId", "name", "birthDate")
    SELECT DISTINCT ON (i."sharedWithId", i."personGroupId")
        i."sharedWithId", i."personGroupId", shared."name", shared."birthDate"
    FROM inserted_rows i
    INNER JOIN person shared
        ON shared."ownerId" = i."sharedById" AND shared."personGroupId" = i."personGroupId"
    ORDER BY i."sharedWithId", i."personGroupId", shared."name" = '', shared."birthDate" IS NULL
    ON CONFLICT ("ownerId", "personGroupId") DO UPDATE
    SET
        "name" = CASE WHEN person."name" = '' THEN EXCLUDED."name" ELSE person."name" END,
        "birthDate" = COALESCE(person."birthDate", EXCLUDED."birthDate")
    WHERE (person."name" = '' AND EXCLUDED."name" <> '')
        OR (person."birthDate" IS NULL AND EXCLUDED."birthDate" IS NOT NULL);
    RETURN NULL;
END
$$;

DROP TRIGGER IF EXISTS "person_user_after_insert" ON "person_user";
CREATE OR REPLACE TRIGGER "person_user_after_insert"
    AFTER INSERT ON "person_user"
    REFERENCING NEW TABLE AS "inserted_rows"
    FOR EACH STATEMENT
    EXECUTE FUNCTION person_user_after_insert();

DROP TRIGGER IF EXISTS "person_user_updatedAt" ON "person_user";
CREATE OR REPLACE TRIGGER "person_user_updatedAt"
    BEFORE UPDATE ON "person_user"
    FOR EACH ROW
    EXECUTE FUNCTION updated_at();

INSERT INTO "migration_overrides" ("name", "value") VALUES
    ('function_person_user_after_insert', '{"type":"function","name":"person_user_after_insert","sql":"CREATE OR REPLACE FUNCTION person_user_after_insert()\n  RETURNS TRIGGER\n  LANGUAGE PLPGSQL\n  AS $$\n    BEGIN\n      INSERT INTO person (\"ownerId\", \"personGroupId\", \"name\", \"birthDate\")\n      SELECT DISTINCT ON (i.\"sharedWithId\", i.\"personGroupId\")\n        i.\"sharedWithId\", i.\"personGroupId\", shared.\"name\", shared.\"birthDate\"\n      FROM inserted_rows i\n      INNER JOIN person shared\n        ON shared.\"ownerId\" = i.\"sharedById\" AND shared.\"personGroupId\" = i.\"personGroupId\"\n      ORDER BY i.\"sharedWithId\", i.\"personGroupId\", shared.\"name\" = '''', shared.\"birthDate\" IS NULL\n      ON CONFLICT (\"ownerId\", \"personGroupId\") DO UPDATE\n      SET\n        \"name\" = CASE WHEN person.\"name\" = '''' THEN EXCLUDED.\"name\" ELSE person.\"name\" END,\n        \"birthDate\" = COALESCE(person.\"birthDate\", EXCLUDED.\"birthDate\")\n      WHERE (person.\"name\" = '''' AND EXCLUDED.\"name\" <> '''')\n        OR (person.\"birthDate\" IS NULL AND EXCLUDED.\"birthDate\" IS NOT NULL);\n      RETURN NULL;\n    END\n  $$;"}'::jsonb),
    ('function_person_delete_shares', '{"type":"function","name":"person_delete_shares","sql":"CREATE OR REPLACE FUNCTION person_delete_shares()\n  RETURNS TRIGGER\n  LANGUAGE PLPGSQL\n  AS $$\n    BEGIN\n      DELETE FROM person_user\n      USING deleted_rows\n      WHERE person_user.\"personGroupId\" = deleted_rows.\"personGroupId\"\n        AND person_user.\"sharedWithId\" = deleted_rows.\"ownerId\";\n      RETURN NULL;\n    END\n  $$;"}'::jsonb),
    ('trigger_person_delete_shares', '{"type":"trigger","name":"person_delete_shares","sql":"CREATE OR REPLACE TRIGGER \"person_delete_shares\"\n  AFTER DELETE ON \"person\"\n  REFERENCING OLD TABLE AS \"deleted_rows\"\n  FOR EACH STATEMENT\n  EXECUTE FUNCTION person_delete_shares();"}'::jsonb),
    ('trigger_person_user_after_insert', '{"type":"trigger","name":"person_user_after_insert","sql":"CREATE OR REPLACE TRIGGER \"person_user_after_insert\"\n  AFTER INSERT ON \"person_user\"\n  REFERENCING NEW TABLE AS \"inserted_rows\"\n  FOR EACH STATEMENT\n  EXECUTE FUNCTION person_user_after_insert();"}'::jsonb),
    ('trigger_person_user_updatedAt', '{"type":"trigger","name":"person_user_updatedAt","sql":"CREATE OR REPLACE TRIGGER \"person_user_updatedAt\"\n  BEFORE UPDATE ON \"person_user\"\n  FOR EACH ROW\n  EXECUTE FUNCTION updated_at();"}'::jsonb)
ON CONFLICT ("name") DO UPDATE SET "value" = EXCLUDED."value";

-- ---------------------------------------------------------------------------
-- 1790693088454-AddPersonUserTableSharedBySharedWithConstraint
-- ---------------------------------------------------------------------------

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'person_user_sharedBy_sharedWith_chk'
    ) THEN
        ALTER TABLE "person_user"
            ADD CONSTRAINT "person_user_sharedBy_sharedWith_chk" CHECK ("sharedById" != "sharedWithId");
    END IF;
END
$$;

-- ---------------------------------------------------------------------------
-- 1792213725597-AddAssetFaceAssetState
-- ---------------------------------------------------------------------------

ALTER TABLE "asset_face" ADD COLUMN IF NOT EXISTS "ownerId" uuid;
ALTER TABLE "asset_face" ADD COLUMN IF NOT EXISTS "assetVisibility" asset_visibility_enum;
ALTER TABLE "asset_face" ADD COLUMN IF NOT EXISTS "assetDeletedAt" timestamp with time zone;

CREATE OR REPLACE FUNCTION asset_face_set_asset_state()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    SELECT "ownerId", "visibility", "deletedAt"
    INTO NEW."ownerId", NEW."assetVisibility", NEW."assetDeletedAt"
    FROM asset
    WHERE "id" = NEW."assetId"
    FOR SHARE;
    RETURN NEW;
END
$$;

CREATE OR REPLACE FUNCTION asset_face_update_asset_state()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    UPDATE asset_face
    SET "ownerId" = NEW."ownerId", "assetVisibility" = NEW."visibility", "assetDeletedAt" = NEW."deletedAt"
    WHERE "assetId" = NEW."id";
    RETURN NULL;
END
$$;

DROP TRIGGER IF EXISTS asset_face_updated_at ON asset_face;
DROP TRIGGER IF EXISTS "asset_face_updatedAt" ON "asset_face";
CREATE OR REPLACE TRIGGER "asset_face_updatedAt"
    BEFORE UPDATE ON "asset_face"
    FOR EACH ROW
    WHEN ((OLD."ownerId", OLD."assetVisibility", OLD."assetDeletedAt") IS NOT DISTINCT FROM (NEW."ownerId", NEW."assetVisibility", NEW."assetDeletedAt"))
    EXECUTE FUNCTION updated_at();

DROP TRIGGER IF EXISTS "asset_face_update_asset_state" ON "asset";
CREATE OR REPLACE TRIGGER "asset_face_update_asset_state"
    AFTER UPDATE ON "asset"
    FOR EACH ROW
    WHEN ((OLD."ownerId", OLD."visibility", OLD."deletedAt") IS DISTINCT FROM (NEW."ownerId", NEW."visibility", NEW."deletedAt"))
    EXECUTE FUNCTION asset_face_update_asset_state();

DROP TRIGGER IF EXISTS "asset_face_set_asset_state" ON "asset_face";
CREATE OR REPLACE TRIGGER "asset_face_set_asset_state"
    BEFORE INSERT ON "asset_face"
    FOR EACH ROW
    EXECUTE FUNCTION asset_face_set_asset_state();

UPDATE "asset_face"
SET
    "ownerId" = "asset"."ownerId",
    "assetVisibility" = "asset"."visibility",
    "assetDeletedAt" = "asset"."deletedAt"
FROM "asset"
WHERE "asset"."id" = "asset_face"."assetId"
  AND ("asset_face"."ownerId" IS NULL OR "asset_face"."assetVisibility" IS NULL);

DO $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM information_schema.columns
        WHERE table_schema = 'public'
          AND table_name = 'asset_face'
          AND column_name = 'ownerId'
          AND is_nullable = 'YES'
    ) THEN
        ALTER TABLE "asset_face"
            ALTER COLUMN "ownerId" SET NOT NULL,
            ALTER COLUMN "assetVisibility" SET NOT NULL;
    END IF;
END
$$;

CREATE INDEX IF NOT EXISTS "asset_face_personGroupId_ownerId_assetId_timeline_idx"
    ON "asset_face" ("personGroupId", "ownerId", "assetId")
    WHERE (
        "deletedAt" IS NULL
        AND "isVisible" IS TRUE
        AND "assetVisibility" = 'timeline'
        AND "assetDeletedAt" IS NULL
    );

ANALYZE "asset_face";

INSERT INTO "migration_overrides" ("name", "value") VALUES
    ('trigger_asset_face_updatedAt', '{"type":"trigger","name":"asset_face_updatedAt","sql":"CREATE OR REPLACE TRIGGER \"asset_face_updatedAt\"\n  BEFORE UPDATE ON \"asset_face\"\n  FOR EACH ROW\n  WHEN ((OLD.\"ownerId\", OLD.\"assetVisibility\", OLD.\"assetDeletedAt\") IS NOT DISTINCT FROM (NEW.\"ownerId\", NEW.\"assetVisibility\", NEW.\"assetDeletedAt\"))\n  EXECUTE FUNCTION updated_at();"}'::jsonb),
    ('function_asset_face_set_asset_state', '{"type":"function","name":"asset_face_set_asset_state","sql":"CREATE OR REPLACE FUNCTION asset_face_set_asset_state()\n  RETURNS TRIGGER\n  LANGUAGE PLPGSQL\n  AS $$\n    BEGIN\n      SELECT \"ownerId\", \"visibility\", \"deletedAt\"\n      INTO NEW.\"ownerId\", NEW.\"assetVisibility\", NEW.\"assetDeletedAt\"\n      FROM asset\n      WHERE \"id\" = NEW.\"assetId\"\n      FOR SHARE;\n      RETURN NEW;\n    END\n  $$;"}'::jsonb),
    ('function_asset_face_update_asset_state', '{"type":"function","name":"asset_face_update_asset_state","sql":"CREATE OR REPLACE FUNCTION asset_face_update_asset_state()\n  RETURNS TRIGGER\n  LANGUAGE PLPGSQL\n  AS $$\n    BEGIN\n      UPDATE asset_face\n      SET \"ownerId\" = NEW.\"ownerId\", \"assetVisibility\" = NEW.\"visibility\", \"assetDeletedAt\" = NEW.\"deletedAt\"\n      WHERE \"assetId\" = NEW.\"id\";\n      RETURN NULL;\n    END\n  $$;"}'::jsonb),
    ('trigger_asset_face_update_asset_state', '{"type":"trigger","name":"asset_face_update_asset_state","sql":"CREATE OR REPLACE TRIGGER \"asset_face_update_asset_state\"\n  AFTER UPDATE ON \"asset\"\n  FOR EACH ROW\n  WHEN ((OLD.\"ownerId\", OLD.\"visibility\", OLD.\"deletedAt\") IS DISTINCT FROM (NEW.\"ownerId\", NEW.\"visibility\", NEW.\"deletedAt\"))\n  EXECUTE FUNCTION asset_face_update_asset_state();"}'::jsonb),
    ('trigger_asset_face_set_asset_state', '{"type":"trigger","name":"asset_face_set_asset_state","sql":"CREATE OR REPLACE TRIGGER \"asset_face_set_asset_state\"\n  BEFORE INSERT ON \"asset_face\"\n  FOR EACH ROW\n  EXECUTE FUNCTION asset_face_set_asset_state();"}'::jsonb),
    ('index_asset_face_personGroupId_ownerId_assetId_timeline_idx', '{"type":"index","name":"asset_face_personGroupId_ownerId_assetId_timeline_idx","sql":"CREATE INDEX \"asset_face_personGroupId_ownerId_assetId_timeline_idx\" ON \"asset_face\" (\"personGroupId\", \"ownerId\", \"assetId\") WHERE (\"deletedAt\" IS NULL AND \"isVisible\" IS TRUE AND \"assetVisibility\" = ''timeline'' AND \"assetDeletedAt\" IS NULL);"}'::jsonb)
ON CONFLICT ("name") DO UPDATE SET "value" = EXCLUDED."value";

-- ---------------------------------------------------------------------------
-- 1792511451454-AddPasskeyTable
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS "passkey" (
    "id" uuid NOT NULL DEFAULT uuid_generate_v4(),
    "name" character varying,
    "credentialId" character varying NOT NULL,
    "publicKey" bytea NOT NULL,
    "counter" bigint NOT NULL DEFAULT 0,
    "transports" character varying[] NOT NULL,
    "backedUp" boolean NOT NULL DEFAULT false,
    "deviceType" character varying NOT NULL,
    "userId" uuid NOT NULL,
    "createdAt" timestamp with time zone NOT NULL DEFAULT now(),
    "updatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    "usedAt" timestamp with time zone,
    "updateId" uuid NOT NULL DEFAULT immich_uuid_v7(),
    CONSTRAINT "passkey_userId_fkey" FOREIGN KEY ("userId") REFERENCES "user" ("id") ON UPDATE CASCADE ON DELETE CASCADE,
    CONSTRAINT "passkey_credentialId_uq" UNIQUE ("credentialId"),
    CONSTRAINT "passkey_pkey" PRIMARY KEY ("id")
);

CREATE INDEX IF NOT EXISTS "passkey_userId_idx" ON "passkey" ("userId");
CREATE INDEX IF NOT EXISTS "passkey_updateId_idx" ON "passkey" ("updateId");

CREATE TABLE IF NOT EXISTS "auth_challenge" (
    "id" uuid NOT NULL DEFAULT uuid_generate_v4(),
    "type" character varying NOT NULL,
    "challenge" character varying NOT NULL,
    "userId" uuid,
    "createdAt" timestamp with time zone NOT NULL DEFAULT now(),
    "expiresAt" timestamp with time zone NOT NULL,
    CONSTRAINT "auth_challenge_userId_fkey" FOREIGN KEY ("userId") REFERENCES "user" ("id") ON UPDATE CASCADE ON DELETE CASCADE,
    CONSTRAINT "auth_challenge_challenge_uq" UNIQUE ("challenge"),
    CONSTRAINT "auth_challenge_pkey" PRIMARY KEY ("id")
);

CREATE INDEX IF NOT EXISTS "auth_challenge_userId_idx" ON "auth_challenge" ("userId");

DROP TRIGGER IF EXISTS "passkey_updatedAt" ON "passkey";
CREATE OR REPLACE TRIGGER "passkey_updatedAt"
    BEFORE UPDATE ON "passkey"
    FOR EACH ROW
    EXECUTE FUNCTION updated_at();

INSERT INTO "migration_overrides" ("name", "value") VALUES
    ('trigger_passkey_updatedAt', '{"type":"trigger","name":"passkey_updatedAt","sql":"CREATE OR REPLACE TRIGGER \"passkey_updatedAt\"\n  BEFORE UPDATE ON \"passkey\"\n  FOR EACH ROW\n  EXECUTE FUNCTION updated_at();"}'::jsonb)
ON CONFLICT ("name") DO UPDATE SET "value" = EXCLUDED."value";

-- ---------------------------------------------------------------------------
-- 1792517020180-AddUpdateIdIndexes
-- ---------------------------------------------------------------------------

CREATE INDEX IF NOT EXISTS "stack_updateId_idx" ON "stack" ("updateId");
CREATE INDEX IF NOT EXISTS "asset_face_updateId_idx" ON "asset_face" ("updateId");
CREATE INDEX IF NOT EXISTS "workflow_updateId_idx" ON "workflow" ("updateId");

-- ---------------------------------------------------------------------------
-- 1792568637987-AddAssetOwnerIdUpdateIdIndex
-- ---------------------------------------------------------------------------

CREATE INDEX IF NOT EXISTS "asset_ownerId_updateId_idx" ON "asset" ("ownerId", "updateId");

-- ---------------------------------------------------------------------------
-- 1795125596774-AddAssetVideoIsFragmented
-- ---------------------------------------------------------------------------

ALTER TABLE "asset_video" ADD COLUMN IF NOT EXISTS "isFragmented" boolean NOT NULL DEFAULT false;

UPDATE "asset_video"
SET "isFragmented" = true
WHERE "formatLongName" = 'QuickTime / MOV' AND "frameCount" = 0 AND "isFragmented" = false;

-- ---------------------------------------------------------------------------
-- 1795460399401-AddSessionSyncCheckpointIsPendingReset
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION asset_ocr_set_is_pending_reset()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    UPDATE session_sync_checkpoint
    SET "isPendingReset" = true
    WHERE type = 'AssetOcrV1';
    RETURN NULL;
END
$$;

DROP TRIGGER IF EXISTS "asset_ocr_set_is_pending_reset" ON "asset_ocr";
CREATE OR REPLACE TRIGGER "asset_ocr_set_is_pending_reset"
    AFTER TRUNCATE ON "asset_ocr"
    FOR EACH STATEMENT
    EXECUTE FUNCTION asset_ocr_set_is_pending_reset();

ALTER TABLE "session_sync_checkpoint" ADD COLUMN IF NOT EXISTS "isPendingReset" boolean NOT NULL DEFAULT false;

INSERT INTO "migration_overrides" ("name", "value") VALUES
    ('function_asset_ocr_set_is_pending_reset', '{"type":"function","name":"asset_ocr_set_is_pending_reset","sql":"CREATE OR REPLACE FUNCTION asset_ocr_set_is_pending_reset()\n  RETURNS TRIGGER\n  LANGUAGE PLPGSQL\n  AS $$\n    BEGIN\n      UPDATE session_sync_checkpoint\n      SET \"isPendingReset\" = true\n      WHERE type = ''AssetOcrV1'';\n      RETURN NULL;\n    END\n  $$;"}'::jsonb),
    ('trigger_asset_ocr_set_is_pending_reset', '{"type":"trigger","name":"asset_ocr_set_is_pending_reset","sql":"CREATE OR REPLACE TRIGGER \"asset_ocr_set_is_pending_reset\"\n  AFTER TRUNCATE ON \"asset_ocr\"\n  FOR EACH STATEMENT\n  EXECUTE FUNCTION asset_ocr_set_is_pending_reset();"}'::jsonb)
ON CONFLICT ("name") DO UPDATE SET "value" = EXCLUDED."value";

-- ---------------------------------------------------------------------------
-- 1795463242422-AddAuthChallengeCodeChallenge
-- ---------------------------------------------------------------------------

ALTER TABLE "auth_challenge" ADD COLUMN IF NOT EXISTS "codeChallenge" character varying;

-- ---------------------------------------------------------------------------
-- 1795654396198-AssetOriginalPathByteOrder
-- ---------------------------------------------------------------------------

DROP INDEX IF EXISTS "asset_originalPath_libraryId_idx";
DROP INDEX IF EXISTS asset_original_path_library_id_idx;

DO $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM pg_attribute a
        JOIN pg_collation c ON a.attcollation = c.oid
        WHERE a.attrelid = 'asset'::regclass
          AND a.attname = 'originalPath'
          AND c.collname <> 'C'
    ) THEN
        ALTER TABLE "asset" ALTER COLUMN "originalPath" TYPE character varying COLLATE "C";
    END IF;
END
$$;

CREATE INDEX IF NOT EXISTS "asset_libraryId_originalPath_idx"
    ON "asset" ("libraryId", "originalPath")
    INCLUDE ("id", "isOffline", "isExternal", "status", "fileModifiedAt");