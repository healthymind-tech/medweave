# 失敗說明（HfsExplain、ds::explain）：發生了什麼、原因、該怎麼做，依穩定的原因代碼
# （crates/rest/src/explain.rs）。%name% 由 assets/explain.js 代入。

explain-what-to-do = 建議做法：
explain-items = 受影響項目與技術細節（%count%）
explain-more = …以及另外 %count% 項
explain-retry = 重試失敗的項目
explain-retry-plan = 再試一次
explain-retry-busy = 重試中…
explain-retry-failed = 無法開始重試：%detail%
explain-without-examples = 不含範例重新安裝
explain-other-edition = 這個套件的 %near% 版
explain-list-separator = {" / "}

explain-resource_type_not_in_version-title-example = 跳過 %count% 個其他版本的範例
explain-resource_type_not_in_version-cause-example = %type% 是 %available% 才有的資源類型，此端點是 %version%。這是套件附帶的另一版本範例，不影響套件的定義。
explain-resource_type_not_in_version-title = 跳過 %count% 筆 FHIR %version% 沒有的資源類型
explain-resource_type_not_in_version-cause = %type% 是 %available% 才有的資源類型，不是 FHIR %version%（此端點）的資源類型。這是套件為另一版本附帶的內容，不影響它在 FHIR %version% 的定義。
explain-resource_type_not_in_version-action = 要使用它，請在 %near% 端點安裝 %alt%。
explain-resource_type_not_in_version-title-rest = 此端點無法儲存 %type%
explain-resource_type_not_in_version-cause-rest = %type% 是 %available% 才有的資源類型，此端點是 FHIR %version%，沒有這個類型。
explain-resource_type_not_in_version-action-rest = 請在 %near% 端點建立它，或改用 FHIR %version% 有的資源類型。

explain-unknown_resource_type-title = 未知的資源類型（%count%）
explain-unknown_resource_type-cause = %type% 不是任何 FHIR 版本的資源類型。資源類型名稱區分大小寫。
explain-unknown_resource_type-action = 請對照端點的 CapabilityStatement 檢查拼字（Patient，不是 patient）。

explain-invalid_json-title = 不是有效 JSON 的檔案（%count%）
explain-invalid_json-cause = 這個檔案無法解析為 JSON，因此沒有寫入任何內容。套件的其他部分不受影響。
explain-invalid_json-action = 請回報給套件發布者，或修正 JSON 後再試一次。

explain-unreadable_entry-title = 套件中無法讀取的檔案（%count%）
explain-unreadable_entry-cause = 壓縮檔中的項目損毀、過大，或不是一般檔案。
explain-unreadable_entry-action = 請重新下載或重新上傳套件；若仍發生，請回報給發布者。

explain-invalid_resource-title = 因格式無效而被拒絕的資源（%count%）
explain-invalid_resource-cause = 伺服器因結構無效拒絕了這筆資源（缺少或不一致的 resourceType、id 不正確等）。
explain-invalid_resource-action = 依技術細節修正資源後再儲存。

explain-profile_validation_failed-title = 驗證失敗的資源（%count%）
explain-profile_validation_failed-cause = 資源不符合它的 profile 或 FHIR 規格，而此端點要求通過驗證。
explain-profile_validation_failed-action = 修正列出的問題，或在端點設定中調整驗證模式。

explain-package_not_found-title = 找不到套件
explain-package_not_found-cause = 套件登錄庫中沒有 %package%，或沒有這個版本。
explain-package_not_found-action = 請檢查名稱與版本，或上傳套件 .tgz。

explain-dependency_not_found-title = 找不到的相依套件（%count%）
explain-dependency_not_found-cause = 這個套件需要的 %dependency% 不在登錄庫中，因此沒有安裝；依賴它的 profile 可能無法驗證。
explain-dependency_not_found-action = 請上傳該相依套件的 .tgz，或在計畫中略過它（若不需要）。

explain-package_fhir_version_mismatch-title = FHIR %packageversions% 的套件安裝到 FHIR %version% 端點
explain-package_fhir_version_mismatch-cause = R4 與 R4B 的規範資源大多可以互通，所以套件會安裝；FHIR %version% 沒有的資源類型會被跳過。
explain-package_fhir_version_mismatch-action = 若有發布 FHIR %version% 版的套件，建議改用它。

explain-package_fhir_version_incompatible-title = 套件屬於其他 FHIR 版本
explain-package_fhir_version_incompatible-cause = %package% 是為 FHIR %packageversions% 製作的；此端點是 FHIR %version%，無法使用它的定義，因此不會安裝。
explain-package_fhir_version_incompatible-action = 請安裝到 FHIR %packageversions% 的端點，或選擇該套件的 FHIR %version% 版。
explain-package_fhir_version_incompatible-cause-to-r5 = %package% 是為 FHIR %packageversions% 製作的；此端點是 FHIR R5。R5 改動了許多資源（MedicationRequest.medication、Encounter.class、Subscription 等），套件中的設定檔與搜尋參數會描述 R5 資源沒有的元素，因此不會安裝。
explain-package_fhir_version_incompatible-action-to-r5 = 若有發布，請改用該套件的 FHIR R5 版（名稱常為 ….r5），或將它安裝到 R4 或 R4B 端點。
explain-package_fhir_version_incompatible-cause-from-r5 = %package% 是為 FHIR %packageversions% 製作的；此端點是 FHIR %version%。其設定檔與搜尋參數描述的是 R5 資源，FHIR %version% 端點無法儲存，因此不會安裝。
explain-package_fhir_version_incompatible-action-from-r5 = 請安裝到 FHIR R5 端點（可在「FHIR 端點」建立），或改用該套件的 FHIR %version% 版。
explain-package_fhir_version_incompatible-title-dependency = 已略過屬於其他 FHIR 版本的相依套件（%count%）
explain-package_fhir_version_incompatible-cause-dependency = %dependency% 是為 FHIR %packageversions% 製作的；此端點是 FHIR %version%，因此不會隨套件一起安裝。以它為基礎的設定檔可能無法驗證。
explain-package_fhir_version_incompatible-action-dependency = 若有發布，請安裝該相依套件的 FHIR %version% 版，或將套件安裝到 FHIR %packageversions% 的端點。

explain-registry_unreachable-title = 無法連線到套件登錄庫
explain-registry_unreachable-cause = 登錄庫沒有回應（網路、逾時或伺服器錯誤），所以下載失敗。套件本身沒有問題。
explain-registry_unreachable-action = 請稍後再試。若持續失敗，請檢查本伺服器的網路連線或 HFS_PACKAGE_REGISTRY 設定。

explain-registry_off-title = 套件登錄庫已關閉
explain-registry_off-cause = 本伺服器不下載套件（HFS_PACKAGE_REGISTRY=off），而快取中沒有 %package%。
explain-registry_off-action = 請改為上傳套件 .tgz。

explain-terminology_unreachable-title = 術語伺服器無法連線，術語未送出（%count%）
explain-terminology_unreachable-cause = 術語伺服器沒有回應，因此這些 CodeSystem、ValueSet 或 ConceptMap 沒有載入。套件的其他內容都已安裝。
explain-terminology_unreachable-action = 等術語伺服器恢復後，重試失敗的項目。

explain-terminology_rejected-title = 術語伺服器拒絕的術語資源（%count%）
explain-terminology_rejected-cause = 術語伺服器有回應，但不接受這筆資源。
explain-terminology_rejected-action = 請查看技術細節；這通常需要修正套件。

explain-version_conflict-title = 已被其他人修改
explain-version_conflict-cause = 這筆資源在載入後被修改過，儲存會覆蓋那次變更。
explain-version_conflict-action = 請重新載入資源後再修改一次。

explain-storage_error-title = 資料庫錯誤，未儲存（%count%）
explain-storage_error-cause = 寫入時資料庫發生錯誤。內容本身沒有問題。
explain-storage_error-action = 請重試失敗的項目；若持續失敗，請檢查資料庫。

explain-permission_denied-title = 沒有權限
explain-permission_denied-cause = 你的登入身分不允許在此端點執行這個動作。
explain-permission_denied-action = 請向管理員申請權限，或改用其他帳號登入。

explain-unknown-title = 失敗（%count%）
explain-unknown-cause = 伺服器回報了一個未分類的錯誤。
explain-unknown-action = 請查看下方的技術細節。

explain-preview-again = 重新預覽
explain-preview_discarded-title = 預覽已捨棄
explain-preview_discarded-cause = %package% 的預覽已被捨棄，無法再從它安裝。沒有安裝任何內容。
explain-preview_discarded-action = 如仍要安裝，請重新預覽此套件。
explain-preview_consumed-title = 預覽已用於安裝
explain-preview_consumed-cause = %package% 的預覽已經用來安裝，無法再次從它繼續。
explain-preview_consumed-action = 請到「工作」查看那次安裝；如要再安裝一次，請重新預覽此套件。
explain-preview_superseded-title = 預覽已被取代
explain-preview_superseded-cause = %package% 有較新的預覽（不同選項或版本）取代了這一份，無法從它繼續。
explain-preview_superseded-action = 請繼續最新的預覽，或重新預覽此套件。
explain-install_cancelled-title = 安裝已取消：已寫入 %written% 筆資源
explain-install_cancelled-cause = 安裝在寫入 %package% 的部分資源後被取消。已寫入的資源會保留並登記在此套件名下，不會自動復原。
explain-install_cancelled-action = 移除此套件即可刪除已寫入的資源，或重新安裝以完成。
explain-reindex_running-title = 已有重建索引正在執行
explain-reindex_running-cause = 同一端點一次只能執行一個整體重建索引。
explain-reindex_running-action = 請等待執行中的重建完成，其進度顯示於此。
explain-reindex_failed-title = 重建索引失敗
explain-reindex_failed-cause = 重建在完成前停止。尚未處理到的資源還無法以新的 SearchParameter 搜尋。
explain-reindex_failed-action = 請再試一次；若持續失敗，請查看伺服器記錄。
explain-reindex_interrupted-title = 重建期間伺服器停止了
explain-reindex_interrupted-cause = 伺服器重新啟動或停止時，重建索引仍在執行。它重建的部分都沒有被記錄為最新，因此這些類型仍待重建。
explain-reindex_interrupted-action = 請再重建一次；仍待重建的類型會顯示在頁首。
explain-reindex_resource_rejected-title = 搜尋索引無法收錄的資源（%count%）
explain-reindex_resource_rejected-cause = 搜尋索引拒絕了這些資源（%type%），或無法讀取其儲存的內容。資源仍然保存著，但搜尋找不到它們；再次重建也會同樣失敗。
explain-reindex_resource_rejected-action = 逐一開啟這些資源，修正或重新儲存後，再重建該類型的索引。
explain-reindex-again = 重新建立索引
