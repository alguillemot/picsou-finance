-- Fortuneo may keep the encrypted login and password of a member who ticked "remember my
-- credentials" (#1756), as CORUM does. The CHECK is rebuilt from its latest definition (V176) with
-- FORTUNEO added; the sidecar codes test keeps it equal to the banks that store credentials.
ALTER TABLE sidecar_session DROP CONSTRAINT ck_sidecar_session_credentials;
ALTER TABLE sidecar_session ADD CONSTRAINT ck_sidecar_session_credentials
    CHECK (encrypted_credentials IS NULL
        OR bank IN ('AMEX', 'BANQUE_POPULAIRE', 'BOURSO', 'CAISSE_EPARGNE', 'CIC', 'CMES', 'CORUM',
                    'FORTUNEO', 'LINXEA'));
