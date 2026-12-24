PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE radios (mac TEXT PRIMARY KEY, json TEXT NOT NULL);
CREATE TABLE ps_corrections (
                 mac TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (mac, key));
CREATE TABLE sessions (
                 id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 created_ms INTEGER NOT NULL, used_ms INTEGER NOT NULL);
INSERT INTO sessions VALUES('3bdee93462c0a05e','Shack',1798117978734,1798117978734);
CREATE TABLE session_kv (
                 session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 key TEXT NOT NULL, value TEXT NOT NULL, PRIMARY KEY (session, key));
CREATE TABLE blobs (
                 session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 store TEXT NOT NULL, key TEXT NOT NULL, meta TEXT NOT NULL, data BLOB NOT NULL,
                 PRIMARY KEY (session, store, key));
CREATE TABLE tx_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session TEXT NOT NULL, mac TEXT NOT NULL, start_ms INTEGER NOT NULL,
                 duration_s REAL NOT NULL, freq_hz REAL NOT NULL, band TEXT NOT NULL, mode TEXT NOT NULL,
                 label TEXT NOT NULL, text TEXT NOT NULL, result TEXT NOT NULL, cut INTEGER NOT NULL,
                 call TEXT NOT NULL, locator TEXT NOT NULL, address TEXT NOT NULL, radio_name TEXT NOT NULL,
                 peak_w REAL NOT NULL, swr_max REAL NOT NULL, data BLOB NOT NULL,
                 UNIQUE (session, mac, start_ms));
CREATE TABLE logbooks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 station_call TEXT NOT NULL, operator TEXT NOT NULL, my_grid TEXT NOT NULL, contest TEXT NOT NULL,
                 settings TEXT NOT NULL DEFAULT '{}', created_ms INTEGER NOT NULL);
INSERT INTO logbooks VALUES(1,'Main','M0TST','','IO91','','{}',1798117978729);
INSERT INTO logbooks VALUES(2,'Contest','M0TST','','','CQ-WW-CW','{}',1798117978729);
CREATE TABLE qso_log (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE,
                 call TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, freq_hz REAL NOT NULL,
                 band TEXT NOT NULL, mode TEXT NOT NULL, fields TEXT NOT NULL,
                 created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL, sync TEXT NOT NULL DEFAULT '{}');
INSERT INTO qso_log VALUES(1,1,'G4AAA',1796126430000,1796126430000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"G4AAA","FREQ":"14.074","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120030"}',1798117978730,1798117978730,'{}');
INSERT INTO qso_log VALUES(2,1,'DL1BBC',1796126490000,1796126490000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"DL1BBC","CLUBLOG_QSO_UPLOAD_DATE":"20261224","CLUBLOG_QSO_UPLOAD_STATUS":"M","EQSL_QSL_SENT":"N","FREQ":"14.074","LOTW_QSL_SENT":"N","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QRZCOM_QSO_UPLOAD_DATE":"20261224","QRZCOM_QSO_UPLOAD_STATUS":"M","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120130"}',1798117978730,1798117978734,'{"clublog":{"at":1798117978732,"key":"DL1BBB|202612011201|20M|FT8","logid":"L5"},"qrz":{"at":1798117978732,"key":"DL1BBB|202612011201|20M|FT8","logid":"L8"}}');
INSERT INTO qso_log VALUES(3,1,'K1CCC',1796126550000,1796126550000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"K1CCC","FREQ":"14.074","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120230"}',1798117978731,1798117978731,'{}');
INSERT INTO qso_log VALUES(5,1,'VK2EEE',1796126670000,1796126670000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"VK2EEE","FREQ":"14.074","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120430"}',1798117978731,1798117978731,'{}');
INSERT INTO qso_log VALUES(6,1,'ZS6FFF',1796126730000,1796126730000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"ZS6FFF","CLUBLOG_QSO_UPLOAD_DATE":"20261224","CLUBLOG_QSO_UPLOAD_STATUS":"Y","EQSL_QSLSDATE":"20261224","EQSL_QSL_SENT":"Y","FREQ":"14.074","LOTW_QSLSDATE":"20261224","LOTW_QSL_SENT":"Y","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QRZCOM_QSO_UPLOAD_DATE":"20261224","QRZCOM_QSO_UPLOAD_STATUS":"Y","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120530"}',1798117978731,1798117978731,'{"clublog":{"at":1798117978733,"key":"ZS6FFF|202612011205|20M|FT8","logid":"L21"},"eqsl":{"at":1798117978733,"key":"ZS6FFF|202612011205|20M|FT8","logid":"L22"},"lotw":{"at":1798117978733,"key":"ZS6FFF|202612011205|20M|FT8","logid":"L23"},"qrz":{"at":1798117978733,"key":"ZS6FFF|202612011205|20M|FT8","logid":"L24"}}');
INSERT INTO qso_log VALUES(7,1,'PY2GGG',1796126790000,1796126790000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"PY2GGG","FREQ":"14.074","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120630"}',1798117978731,1798117978731,'{}');
INSERT INTO qso_log VALUES(8,1,'EA8HHH',1796126850000,1796126850000,14074000.0,'20m','FT8','{"APP_X_Y":"7","BAND":"20m","CALL":"EA8HHH","CLUBLOG_QSO_UPLOAD_DATE":"20261224","CLUBLOG_QSO_UPLOAD_STATUS":"Y","EQSL_QSLSDATE":"20261224","EQSL_QSL_SENT":"Y","FREQ":"14.074","LOTW_QSLSDATE":"20261224","LOTW_QSL_SENT":"Y","MODE":"FT8","MY_GRIDSQUARE":"IO91","NAME":"Zoë \"Q\"","NOTES":"line 1\nline 2","QRZCOM_QSO_UPLOAD_DATE":"20261224","QRZCOM_QSO_UPLOAD_STATUS":"Y","QSO_DATE":"20261201","STATION_CALLSIGN":"M0TST","TIME_ON":"120730"}',1798117978732,1798117978732,'{"clublog":{"at":1798117978733,"key":"EA8HHH|202612011207|20M|FT8","logid":"L29"},"eqsl":{"at":1798117978733,"key":"EA8HHH|202612011207|20M|FT8","logid":"L30"},"lotw":{"at":1798117978733,"key":"EA8HHH|202612011207|20M|FT8","logid":"L31"},"qrz":{"at":1798117978733,"key":"EA8HHH|202612011207|20M|FT8","logid":"L32"}}');
INSERT INTO qso_log VALUES(9,2,'OH2ZZZ',1795824060000,1795824060000,0.0,'40m','CW','{"BAND":"40m","CALL":"OH2ZZZ","LOTW_QSLRDATE":"20261205","LOTW_QSL_RCVD":"Y","LOTW_QSL_SENT":"Y","MODE":"CW","QSO_DATE":"20261128","TIME_ON":"0001"}',1798117978734,1798117978734,'{}');
CREATE TABLE lookup_cache (
                 source TEXT NOT NULL, key TEXT NOT NULL, json TEXT NOT NULL, data BLOB NOT NULL, at_ms INTEGER NOT NULL,
                 PRIMARY KEY (source, key));
CREATE TABLE log_services (
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE, service TEXT NOT NULL,
                 config TEXT NOT NULL DEFAULT '{}', held TEXT NOT NULL DEFAULT '',
                 last_ok_ms INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '',
                 PRIMARY KEY (book, service));
INSERT INTO log_services VALUES(1,'qrz','{"account":1,"delay_s":0,"enabled":true}','',0,'');
INSERT INTO log_services VALUES(1,'clublog','{"account":2,"delay_s":0,"enabled":true}','',0,'');
INSERT INTO log_services VALUES(1,'eqsl','{"account":3,"delay_s":0,"enabled":true}','',0,'');
INSERT INTO log_services VALUES(1,'lotw','{"account":4,"delay_s":0,"enabled":true}','',0,'');
CREATE TABLE log_uploads (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 book INTEGER NOT NULL REFERENCES logbooks(id) ON DELETE CASCADE,
                 qso INTEGER REFERENCES qso_log(id) ON DELETE CASCADE,
                 service TEXT NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL DEFAULT '{}',
                 due_ms INTEGER NOT NULL, tries INTEGER NOT NULL DEFAULT 0, rev INTEGER NOT NULL DEFAULT 0,
                 error TEXT NOT NULL DEFAULT '', failed INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL);
INSERT INTO log_uploads VALUES(1,1,1,'clublog','send','{}',0,1,0,'refused',1,1798117978730);
INSERT INTO log_uploads VALUES(2,1,1,'eqsl','send','{}',1798117978730,0,0,'',0,1798117978730);
INSERT INTO log_uploads VALUES(3,1,1,'lotw','send','{}',1798117978730,0,0,'',0,1798117978730);
INSERT INTO log_uploads VALUES(4,1,1,'qrz','send','{}',1798117978730,0,0,'',0,1798117978730);
INSERT INTO log_uploads VALUES(9,1,3,'clublog','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(10,1,3,'eqsl','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(11,1,3,'lotw','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(12,1,3,'qrz','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(17,1,5,'clublog','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(18,1,5,'eqsl','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(19,1,5,'lotw','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(20,1,5,'qrz','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(25,1,7,'clublog','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(26,1,7,'eqsl','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(27,1,7,'lotw','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(28,1,7,'qrz','send','{}',1798117978731,0,0,'',0,1798117978731);
INSERT INTO log_uploads VALUES(33,1,2,'clublog','send','{}',1798117978734,0,0,'',0,1798117978734);
INSERT INTO log_uploads VALUES(34,1,2,'eqsl','send','{}',1798117978734,0,0,'',0,1798117978734);
INSERT INTO log_uploads VALUES(35,1,2,'lotw','send','{}',1798117978734,0,0,'',0,1798117978734);
INSERT INTO log_uploads VALUES(36,1,2,'qrz','send','{}',1798117978734,0,0,'',0,1798117978734);
INSERT INTO log_uploads VALUES(37,1,NULL,'clublog','delete','{"band":"20m","call":"JA1DDD","qso_date":"20261201","sent":{"at":1798117978732,"key":"JA1DDD|202612011203|20M|FT8","logid":"L13"},"station_call":"M0TST","time_on":"120330"}',1798117978734,0,0,'',0,1798117978734);
INSERT INTO log_uploads VALUES(38,1,NULL,'qrz','delete','{"band":"20m","call":"JA1DDD","qso_date":"20261201","sent":{"at":1798117978733,"key":"JA1DDD|202612011203|20M|FT8","logid":"L16"},"station_call":"M0TST","time_on":"120330"}',1798117978734,0,0,'',0,1798117978734);
CREATE TABLE log_accounts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, service TEXT NOT NULL, callsign TEXT NOT NULL,
                 label TEXT NOT NULL DEFAULT '', config TEXT NOT NULL DEFAULT '{}', held TEXT NOT NULL DEFAULT '',
                 last_ok_ms INTEGER NOT NULL DEFAULT 0, last_error TEXT NOT NULL DEFAULT '', created_ms INTEGER NOT NULL);
INSERT INTO log_accounts VALUES(1,'qrz','M0TST','','{}','',1798117978733,'',1798117978729);
INSERT INTO log_accounts VALUES(2,'clublog','M0TST','','{}','',1798117978733,'refused',1798117978730);
INSERT INTO log_accounts VALUES(3,'eqsl','M0TST','','{}','',1798117978733,'',1798117978730);
INSERT INTO log_accounts VALUES(4,'lotw','M0TST','','{}','',1798117978733,'',1798117978730);
CREATE TABLE transcripts (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, call TEXT NOT NULL, radio TEXT NOT NULL, freq_hz INTEGER NOT NULL,
                 mode TEXT NOT NULL, lang TEXT NOT NULL, from_ms INTEGER NOT NULL, to_ms INTEGER NOT NULL,
                 saved_ms INTEGER NOT NULL, count INTEGER NOT NULL, tx_count INTEGER NOT NULL,
                 text TEXT NOT NULL, data TEXT NOT NULL);
CREATE TABLE swr_sweeps (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, mac TEXT NOT NULL, radio TEXT NOT NULL,
                 antenna TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', best TEXT NOT NULL, data TEXT NOT NULL);
CREATE TABLE visits (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, ip TEXT NOT NULL, country TEXT NOT NULL,
                 agent TEXT NOT NULL, tunnel INTEGER NOT NULL, full INTEGER NOT NULL, session_id TEXT NOT NULL,
                 session TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, count INTEGER NOT NULL);
CREATE TABLE blocks (net TEXT PRIMARY KEY, at_ms INTEGER NOT NULL, until_ms INTEGER NOT NULL);
CREATE TABLE log_downloads (
                 service TEXT NOT NULL, login TEXT NOT NULL, since TEXT NOT NULL DEFAULT '',
                 last_run_ms INTEGER NOT NULL DEFAULT 0, last_ok_ms INTEGER NOT NULL DEFAULT 0,
                 result TEXT NOT NULL DEFAULT '', error TEXT NOT NULL DEFAULT '',
                 held TEXT NOT NULL DEFAULT '', held_for TEXT NOT NULL DEFAULT '',
                 PRIMARY KEY (service, login));
CREATE TABLE lotw_certs (
                 id INTEGER PRIMARY KEY, account INTEGER NOT NULL, callsign TEXT NOT NULL, dxcc TEXT NOT NULL,
                 name TEXT NOT NULL DEFAULT '', valid_from_ms INTEGER NOT NULL, valid_to_ms INTEGER NOT NULL,
                 qso_first TEXT NOT NULL, qso_end TEXT NOT NULL, cert_pem TEXT NOT NULL, key_der BLOB NOT NULL,
                 last_upload_ms INTEGER NOT NULL DEFAULT 0, added_ms INTEGER NOT NULL,
                 UNIQUE (account, callsign, dxcc));
CREATE TABLE lotw_users (call TEXT PRIMARY KEY, last_ms INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE ref_dir (
                 prog TEXT NOT NULL, ref TEXT NOT NULL, name TEXT NOT NULL, place TEXT NOT NULL, grid TEXT NOT NULL,
                 active INTEGER NOT NULL, PRIMARY KEY (prog, ref)) WITHOUT ROWID;
PRAGMA writable_schema=ON;
CREATE TABLE IF NOT EXISTS sqlite_sequence(name,seq);
DELETE FROM sqlite_sequence;
INSERT INTO sqlite_sequence VALUES('logbooks',2);
INSERT INTO sqlite_sequence VALUES('log_accounts',4);
INSERT INTO sqlite_sequence VALUES('qso_log',9);
INSERT INTO sqlite_sequence VALUES('log_uploads',38);
CREATE INDEX tx_log_session ON tx_log (session, start_ms);
CREATE INDEX qso_log_book_time ON qso_log (book, start_ms);
CREATE INDEX qso_log_call ON qso_log (call);
CREATE UNIQUE INDEX log_uploads_send ON log_uploads (qso, service) WHERE kind = 'send';
CREATE INDEX transcripts_time ON transcripts (from_ms);
CREATE INDEX swr_sweeps_mac ON swr_sweeps (mac, at_ms);
CREATE INDEX log_uploads_due ON log_uploads (failed, due_ms);
CREATE INDEX visits_end ON visits (end_ms);
PRAGMA writable_schema=OFF;
COMMIT;
