-- 增加托盘驻留偏好和首次设置完成时间，旧设置继续保留。
ALTER TABLE settings ADD COLUMN tray_resident INTEGER NOT NULL DEFAULT 1
    CHECK (tray_resident IN (0, 1));
ALTER TABLE settings ADD COLUMN onboarding_completed_at INTEGER;
