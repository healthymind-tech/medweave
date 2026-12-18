# MedWeave (based on Helios FHIR Server) — UI 訊息目錄
# 語系：繁體中文（台灣）(zh-Hant)
#
# 鍵名與 `en/main.ftl`（來源語系）完全相同。缺少的鍵依 docs/multi-language.md
# 所述的回退鏈回到英文。FHIR 資源類型、操作名（$expand 等）、參數名（_count 等）
# 與 HTTP 動詞依業界慣例保留英文原文。

## Brand / shared terms

-app-name = MedWeave
-org-name = HealthyMind Tech

## Page chrome

app-title = { -app-name }
app-short-name = MedWeave
app-product-line = FHIR 伺服器
app-tagline = FHIR 原生醫療資料基礎設施

nav-dashboard = 儀表板
nav-terminology = 術語
nav-terminology-new-window = 術語（在新分頁開啟）
nav-resources = 資源
nav-settings = 設定
nav-signout = 登出

## Language switcher

language-label = 語言
language-en = 英文
language-es = 西班牙文
language-de = 德文
language-zh-hant = 繁體中文
user-menu-label = 帳戶選單
user-anonymous = 匿名使用者
user-local-hint = 已停用身分驗證
user-logout = 登出

## Home / landing page

home-lede = 由伺服器端渲染、以 HTMX 為主的介面。此面板會以 HTML 片段的方式重新整理。

## Status panel

status-last-checked = 最後檢查時間：{ $timestamp }

## Dashboard / health

dashboard-heading = 伺服器儀表板
health-status-ok = 所有系統運作正常
health-status-degraded = 部分系統已降級
health-uptime = 運作時間：{ $duration }

# Pluralized count — every locale must supply the plural categories its
# grammar requires (CLDR rules; Fluent selects the branch automatically).
resource-count = { $count ->
    [one] { $count }筆資源
   *[other] { $count }筆資源
}

## Terminology browsing

terminology-heading = 術語伺服器
terminology-lede = 將 HFS 連接至 FHIR 術語伺服器。
terminology-configured-heading = 已設定術語伺服器
terminology-configured-body = HFS_TERMINOLOGY_SERVER 指向有效的伺服器 URL。
terminology-configured-open = 開啟術語伺服器
terminology-invalid-heading = HFS_TERMINOLOGY_SERVER 無效。
terminology-invalid-body = 請使用含主機名稱的絕對 HTTP 或 HTTPS URL。可包含路徑與結尾斜線，但不可包含帳密、查詢字串或片段（fragment）。
terminology-invalid-note = 更新環境變數後，重新啟動 HFS。
terminology-setup-heading = 連接術語伺服器
terminology-setup-body = 將 HFS_TERMINOLOGY_SERVER 設為 HFS 應使用的 FHIR 術語伺服器基礎 URL。
terminology-setup-note = 在啟動 HFS 的環境中設定此變數，然後重新啟動伺服器。
terminology-search-label = 搜尋 CodeSystem 與 ValueSet
terminology-search-placeholder = 例如：73211009、「diabetes」、http://snomed.info/sct
terminology-display-language = 顯示語言
terminology-no-results = 找不到符合的概念。

## Common actions

action-search = 搜尋
action-save = 儲存
action-cancel = 取消
action-retry = 重試

## Errors (mirrors OperationOutcome text; see docs/multi-language.md §5)

error-not-found = 找不到要求的資源。
error-unauthorized = 你沒有執行此操作的權限。
error-generic = 發生錯誤，請再試一次。

## Generic "not found" page (#835): a full-page 404 inside the shell, distinct
## from error-not-found above (OperationOutcome text for API responses).

not-found-title = 找不到頁面
not-found-text = 此頁面不存在，或你無法存取。

## Dashboard shell (Figma "Dashboard V1.1")

nav-section-work = 工作
nav-section-batch-data = 批次與資料
nav-section-sql-on-fhir = SQL on FHIR
nav-section-server = 伺服器
nav-section-tools = 工具

nav-home = 首頁
nav-search = 搜尋
nav-resource-editor = 資源編輯器
nav-history-versions = 歷程與版本
nav-compartments = Compartment
nav-batch-transaction = 批次／交易
nav-import = 匯入
nav-export = 匯出
nav-sql-view-definitions = ViewDefinition
nav-sql-queries = SQL 查詢
nav-sql-views = SQL 檢視表
nav-sql-export = SQL 匯出
nav-capability-conformance = 能力與一致性
nav-search-parameters = 搜尋參數
nav-subscriptions = 訂閱
nav-tenants = 租戶

## Tenant maintenance (/ui/tenants)

tenants-title = 租戶維護
tenants-lede = 建立、檢視與刪除此伺服器用來隔離資料的租戶（Tenant）。
tenants-unavailable = 此儲存後端不提供租戶登錄表。
tenants-stat-total = 租戶總數
tenants-stat-total-sub = { $count ->
    [one]已登錄{ $count }個
   *[other]已登錄{ $count }個
}
tenants-stat-resources = 已儲存資源
tenants-stat-resources-sub = 所有租戶合計
tenants-search-placeholder = 依名稱或租戶 ID 搜尋…
tenants-add = 新增租戶
tenants-add-title = 新增租戶
tenants-field-id = 租戶 ID
tenants-field-id-hint = 用於 API（X-Tenant-ID 標頭、URL 前綴、JWT claim）。
tenants-field-name = 顯示名稱（選填）
tenants-field-name-hint = 便於辨識的標籤，不用於路由。
tenants-add-submit = 建立租戶
tenants-col-tenant = 租戶
tenants-col-resources = 資源
tenants-col-created = 建立時間
tenants-col-actions = 操作
tenants-empty = 沒有符合的租戶。
tenants-unregistered = 未登錄
tenants-delete = 刪除租戶
tenants-delete-confirm = 確定要取消登錄租戶「{ $id }」嗎？除非透過 API 清除，否則其已儲存的資料會保留。
tenants-row-provisioning = 建立中…可能需要一點時間。
tenants-row-failed = 無法建立租戶。
tenants-dismiss = 關閉
# Submit-time errors on the Add Tenant form (#317 mirrors the API's id rules).
tenants-error-id-empty = 租戶 ID 不可為空。
tenants-error-id-too-long = 租戶 ID 超過 { $max } 個字元。
tenants-error-id-reserved = 此 ID 保留給內部共用資源使用。
tenants-error-id-invalid-character = 租戶 ID 只能包含字母、數字、'-'、'_'、'.'與'/'。
tenants-error-id-empty-segment = 租戶 ID 不可以'/'開頭或結尾，也不可包含空的區段。
tenants-error-exists = 租戶「{ $id }」已存在。
tenants-error-provisioning = 租戶「{ $id }」正在建立中。
tenants-error-still-provisioning = 租戶「{ $id }」仍在建立中。
tenants-error-not-purged = 租戶「{ $id }」已取消登錄，但其資料「尚未」清除：{ $detail }
tenants-error-list = 無法列出租戶：{ $detail }
tenants-error-count = 無法計算資源數量：{ $detail }
tenants-field-name-placeholder = 範例醫院

tenant-heading = 租戶
tenant-all = 所有租戶
tenant-search-placeholder = 搜尋租戶

theme-toggle-system = 主題：跟隨系統
theme-toggle-light = 主題：淺色
theme-toggle-dark = 主題：深色

fhir-version = FHIR { $version }
fhir-version-heading = FHIR 版本

card-resource-types = 資源類型
card-resource-types-sub = 用於 { $version }
card-stored-resources = 已儲存資源
card-stored-resources-sub = 目前租戶內
card-export-jobs = 匯出工作
card-export-jobs-sub = 執行中（{ $queued } 個已排入佇列）
card-import-jobs = 匯入工作
card-import-jobs-sub = 進行中
card-jobs-unavailable = 無法使用
card-uptime = 運作時間
card-uptime-sub = 自程序啟動起算

chart-title = FHIR 資源數量趨勢
chart-window = 圖表時間範圍
chart-pick-heading = 圖表顯示的資源類型
chart-pick-all = 檢視所有資源類型
chart-pick-filter = 篩選類型
chart-empty = 尚無可繪製的資料——已儲存的資源會在建立後顯示於此。
# Only for a build with no metrics provider at all. A provider that was merely
# slow gets chart-pending-note instead — the two must never be confused (#956).
chart-sample-note = 範例資料：此版本沒有即時指標提供者，因此下方圖表僅為示意，並非實際量測值。
chart-pending-note = 仍在收集此時間範圍的即時數據。數據送達前不會繪製任何內容，也不會顯示示意數字。
chart-pending-empty = 正在等待即時數據…
chart-pending-retry = 立即重試
# #1078: measured, but counted from in-memory write counters rather than an
# exact storage read. A label, not a warning.
chart-approximate-note = 約略值：由近期寫入計數得出，仍在與儲存層核對中。
# #1078: the storage backend cannot count resources at all (e.g. an S3
# primary). Shown in the chart area; the notice line below explains it.
chart-counts-unsupported = 此儲存後端無法提供資源數量。
chart-counts-unsupported-note = 此儲存後端無法計算已儲存的資源數量，因此不顯示總數或圖表。這不代表租戶是空的。
chart-withheld = 未經驗證的登入不會顯示資源數據。
chart-withheld-note = 不顯示總數或圖表：此請求沒有經過驗證的登入，伺服器無法判斷可以顯示哪個租戶的數據。這不代表租戶是空的。
# #1078: when the figures on the page were read. $time is a UTC time,
# prefixed with the date when it is not today (e.g. "14:02:31 UTC").
chart-as-of = 資料時間：{ $time }。
# #1065: a search-index rebuild ($reindex) is running for this tenant. Stored
# resources stay readable by id, but searches can miss them until it finishes.
# $percent is a whole number; $processed and $total are resource counts.
search-index-rebuilding = 搜尋索引重建中——{ $percent }%（{ $total } 筆資源中已處理 { $processed } 筆）。重建完成前，搜尋可能遺漏已儲存的資源。
# The same, before the rebuild has counted the resources it will process.
search-index-rebuilding-counting = 搜尋索引重建中。重建完成前，搜尋可能遺漏已儲存的資源。
# #1125: the tenant's most recent search-index rebuild ended with resources
# left unindexed. $errors is a resource count; $job is the rebuild job id.
search-index-rebuild-failed = { $errors ->
    [one]上次搜尋索引重建留下1筆資源未建立索引。在重建成功之前，搜尋會遺漏該資源；GET $reindex-status/{ $job }可查看是哪一筆。
   *[other]上次搜尋索引重建留下{ $count }筆資源未建立索引。在重建成功之前，搜尋會遺漏這些資源；GET $reindex-status/{ $job }可列出是哪些。
  }
# The same, when the rebuild failed as a whole before naming any resource.
search-index-rebuild-failed-job = 上次搜尋索引重建在完成前就失敗了。在重建成功之前，搜尋可能遺漏已儲存的資源；GET $reindex-status/{ $job } 可查看原因。
search-index-pending = { $types } 種資源類型（{ $count } 筆資源）尚無法以變更後的 SearchParameter 搜尋，需要重建搜尋索引。
search-index-pending-go = 前往 IG 套件重建索引
chart-table-toggle = 以表格檢視
chart-table-when = 時間
chart-focus-series = 聚焦此序列
chart-unfocus-series = 顯示所有序列

## Footer

footer-copyright = © { $year } { -org-name }

## History & Versions (#236)

history-heading = 歷程與版本
history-lede = 比較資源的兩個版本。儲存層具備完整版本管理；此頁透過一般的_history 與 vread API 讀取。
history-type-label = 資源類型
history-id-label = 資源 ID
history-id-placeholder = 資源 ID
history-load = 載入
history-tabs-label = 歷程範圍
history-tab-instance = 單一實例
history-tab-type = 類型動態
history-tab-system = 系統動態
history-versions-label = 版本
history-current = 目前
history-from = 從
history-to = 到
history-show-metadata = 顯示中繼資料變更
history-empty = 載入資源後，選擇兩個版本進行比較。
history-load-error = 無法載入該資源的歷程。
history-not-found = 該資源沒有歷程——請確認類型與 ID。
history-diff-heading = { $from }
history-metadata-hidden = { $count ->
    [one]已隱藏{ $count }項中繼資料變更
   *[other]已隱藏{ $count }項中繼資料變更
}
history-textual = 顯示完整文字差異
history-changes-truncated = 只顯示前 { $count } 項欄位變更；這兩個版本的差異更多。
history-textual-truncated = 只顯示前 { $count } 行；這兩個版本差異過大，無法完整逐行比較。
history-only-metadata = 這兩個版本之間只有中繼資料不同。
history-identical = 這兩個版本完全相同。
history-deleted = { $version } 是刪除操作——沒有可比較的內容。
history-parse-error = 無法將這些版本解析為 JSON。
## Saved queries (#234)


queries-run = 執行
queries-delete = 刪除

## SearchParameter viewer (#238)

sp-heading = 搜尋參數
sp-lede = 瀏覽此伺服器解析搜尋時使用的參數，可依基礎資源類型篩選。已儲存的參數可建立、編輯與刪除；登錄表會依租戶套用變更。
sp-version-label = FHIR 版本
sp-degraded = 目前無法從此伺服器載入搜尋參數——對/SearchParameter 的自我呼叫失敗（啟用身分驗證時，通常表示對外服務權杖遺失或無效）。下次請求時頁面會自動重試。
sp-rail-label = 資源篩選
sp-rail-search = 篩選類型
sp-rail-recent = 最近使用
sp-rail-types = 資源類型
sp-rail-all = 所有類型
sp-facet-type = 類型
sp-facet-type-label = 依參數類型篩選
sp-facet-source = 來源
sp-facet-source-label = 依來源篩選
sp-source-embedded = 內建
sp-source-stored = 已儲存
sp-source-config = 設定檔
sp-chip-conflict = 衝突
sp-chip-duplicate = 定義相同
sp-chip-overrides = 覆寫規格
sp-chip-shadowed = 被遮蔽
sp-col-code = 代碼
sp-col-type = 類型
sp-col-base = 基礎類型
sp-col-expression = 表達式
sp-col-source = 來源
sp-total = { $count } 個參數
sp-pagination-label = 頁數
sp-page-prev = 上一頁
sp-page-next = 下一頁
sp-detail-label = 參數詳細資料
sp-detail-close = 關閉詳細資料
sp-detail-readonly = 規格參數（由資料檔編譯內建）——唯讀。
sp-field-url = 正準 URL (canonical URL)
sp-field-name = 名稱
sp-field-status = 狀態
sp-field-base = 基礎資源類型
sp-field-expression = FHIRPath 表達式
sp-field-description = 說明
sp-field-target = 目標類型
sp-field-components = 組成元件
sp-status-hint = 載入器在載入時會將規格中的 draft 狀態提升為 active。
sp-note-conflict = 與 { $url } 在同一來源內有重複的(base, code)——登錄表會拒絕此衝突(DuplicateCode)。
sp-note-duplicate = 與 { $url } 的定義相同（型別與運算式一致），不論登錄表採用哪一個，搜尋結果都一樣，不需要處理。
sp-note-overrides = 在(base, code)上覆寫 { $url }：已儲存的定義優先於規格參數，因此由此參數解析搜尋。登錄表會記錄一筆 WARN 並列出兩個 URL。
sp-note-shadowed = 在(base, code)上被 { $url } 遮蔽：優先順序較高的來源會解析此位置的搜尋。
sp-note-empty-expression = 表達式為空：擷取器不會建立任何索引列，因此對此參數的所有搜尋都會悄悄回傳空結果。
sp-note-no-target = Reference 類型參數未指定目標類型：鏈結搜尋無法解析被參照的類型。
sp-note-choice-type = Choice 型別表達式：擷取器會先將 ofType(T)／as T 改寫為具體元素（例如 valueQuantity），再對原始儲存的 JSON 求值。
sp-new = 新增搜尋參數
sp-edit = 編輯
sp-delete = 刪除
sp-delete-confirm = 確定要刪除此已儲存的搜尋參數嗎？登錄表重新整理後，使用它的搜尋將不再比對到結果。
cmp-new = 新增 Compartment 定義
cmp-edit = 編輯
cmp-delete = 刪除
cmp-delete-confirm = 確定要刪除此 Compartment 定義嗎？其 Compartment 路由將不再解析。
crud-delete-failed = 無法刪除此項目。

## Compartment viewer & tester (#237)

cmp-heading = Compartment
cmp-lede = 本伺服器用來路由/{"{"}compartment{"}"}/{"{"}id{"}"}/{"{"}type{"}"} 請求的 Compartment 定義，以及一個測試工具，可回答：此類型是否屬於此 Compartment、經由哪些參數，以及伺服器實際執行的搜尋為何？
cmp-rail-label = Compartment 定義
cmp-rail-heading = Compartment
cmp-degraded = 目前無法從本伺服器載入 Compartment 定義——對/CompartmentDefinition 的自我呼叫失敗（啟用驗證時，通常表示對外服務權杖遺失或無效）。頁面會在下一次請求時重試。
cmp-rail-note = 定義是儲存的資源，啟動時由 FHIR 規格植入。此處的編輯與刪除僅限於目前租戶。
cmp-tabs-label = Compartment 區段
cmp-tab-definition = 定義
cmp-tab-members = 成員
cmp-tab-tester = 測試工具
cmp-field-code = 代碼
cmp-field-status = 狀態
cmp-field-url = 正準 URL
cmp-field-version = 版本
cmp-field-publisher = 發行者
cmp-field-description = 說明
cmp-field-search = 搜尋
cmp-field-experimental = 實驗性
cmp-search-why = 若為關閉，表示此 Compartment 不會解析任何 Compartment 路由。
cmp-on = 開啟
cmp-off = 關閉
cmp-yes = 是
cmp-no = 否
cmp-readonly-note = 唯讀：這些值來自編譯進伺服器的規格定義。
cmp-filter-members = 成員
cmp-filter-all = 全部類型
cmp-filter-excluded = 已排除
cmp-member = 成員
cmp-excluded = 已排除
cmp-tester-id = ID
cmp-tester-target = 目標類型（或*）
cmp-tester-run = 測試
cmp-result-member = ✓ 成員 — 經由 { $params }
cmp-result-flat = // 等效的平面搜尋
cmp-result-member-note = 伺服器會將 Compartment 路由解析為對該類型參照參數的這個搜尋。
cmp-result-self = ✓ 成員 — Compartment 資源本身（{"{"}def{"}"}）
cmp-result-self-note = Compartment 實例理所當然屬於自身的 Compartment；路由會直接讀取該資源。
cmp-result-notmember = ✕ { $type } 不是此 Compartment 的成員
cmp-result-notmember-note = 對於非 Compartment 成員的類型，伺服器會回傳 404 並附上 OperationOutcome。
cmp-result-fanout = 展開至 { $count } 個成員類型
cmp-result-fanout-note = 已排除的類型會被略過而非視為失敗——展開時會捨棄非成員類型，不會報錯。
queries-builder-heading = 搜尋建構器
queries-url-label = FHIR 搜尋 URL
queries-url-placeholder = GET /Patient?name=smith&birthdate=ge1980-01-01
queries-recent = 最近
queries-recent-heading = 最近的搜尋
queries-recent-empty = 尚無最近的搜尋——執行一次即會記錄在此。
queries-invalid-url = 請輸入像 GET /Patient?name=smith 這樣的搜尋——資源類型取自路徑。
queries-invalid-fhir-escape = 此查詢含有無效的 FHIR 跳脫字元。請先修正跳脫的值，再以視覺化方式編輯。

queries-conditions = 條件
queries-add-condition = 新增條件
queries-includes = 包含項目
queries-result-controls = 結果控制
queries-remove = 移除
queries-match-is = 是
queries-or = + 或
plain-pill = 白話說明
plain-find = 尋找 {"{type}"} 紀錄
plain-clause = {"{path}"} {"{verb}"} {"{value}"}
plain-clause-no-value = {"{path}"} {"{verb}"}
plain-and = 且
plain-or = 或
plain-arrow = 的
plain-has = 有相關的 {"{type}"}，其 {"{param}"} {"{verb}"} {"{value}"}
plain-has-no-value = 有相關的 {"{type}"}，其 {"{param}"} {"{verb}"}
plain-include = 並一併回傳每個 {"{type}"} 的 {"{param}"}{"{target}"}
plain-revinclude = 另加上所有 {"{param}"} 指向此處的 {"{type}"}
plain-iterate = （遞迴）
plain-count = 每頁顯示 {"{n}"} 筆
plain-unknown-param = 「{"{param}"}」不是 {"{type}"} 的搜尋參數
plain-sort = 依 {"{sort}"} 排序
plain-verb-is = 是
plain-verb-contains = 包含
plain-verb-exact = 完全等於
plain-verb-missing = 存在/不存在
plain-verb-missing-true = 不存在
plain-verb-missing-false = 存在
plain-verb-not = 不是
plain-verb-text = 文字符合
plain-verb-in = 屬於值集
plain-verb-not-in = 不屬於值集
plain-verb-identifier = 識別碼為
plain-verb-of-type = 識別碼類型為
plain-verb-ge = 不早於
plain-verb-le = 不晚於
plain-verb-gt = 晚於
plain-verb-lt = 早於
plain-verb-ne = 不等於
plain-verb-eq = 等於
plain-verb-sa = 起始晚於
plain-verb-eb = 結束早於
plain-verb-ap = 約為
queries-related-heading = 包含相關資料
queries-related-sub = 將相關聯的資源加入結果。
queries-related-add-include = 包含此資源所指向的資源
queries-related-add-revinclude = 包含指向此處的資源
queries-iterate = 遞迴
queries-sort-label = 排序
queries-sort-default = 預設
queries-sort-recent = 最新優先
queries-sort-oldest = 最舊優先
queries-sort-id = ID
queries-modify-heading = 修飾詞
queries-mod-exact = 完整值（含大小寫與重音）
queries-mod-contains = 文字中任意位置符合
queries-mod-missing = 欄位存在／不存在
queries-mod-text = 進階文字處理
queries-mod-not = 所有值皆不符合
queries-mod-above = 此項或其上層
queries-mod-below = 此項或其下層
queries-mod-in = 值集的成員
queries-mod-not-in = 非值集的成員
queries-mod-identifier = 以識別碼比對參照
queries-mod-of-type = 比對識別碼的類型、系統與值
queries-chain-into = 依被參照資源的屬性篩選
queries-chain-any-target = 任一
queries-has-pill = 有相關的
queries-has-type-placeholder = 資源類型
queries-has-via = 連結參數
queries-has-where = 且其
queries-add-has = ⧉ 篩選連結至此處的資源
queries-param-placeholder = 參數
queries-param-none = 沒有符合的參數
queries-param-unknown = 不是 {"{type}"} 的搜尋參數。請從清單中選擇。
queries-value-placeholder = 值
queries-results = 結果
queries-results-total = { $count } 筆結果
queries-results-total-partial = { $count }+ 筆結果
queries-results-included = 已包含 { $count } 筆
queries-results-empty = 沒有結果。
queries-searching = 搜尋中…
queries-search-elapsed = 已耗時 { $seconds } 秒
queries-search-cancel = 取消
queries-search-slow = 這次搜尋比預期花更久時間。可以繼續等待或取消。
queries-search-keep-waiting = 繼續等待
queries-results-previous = 先前的結果
queries-col-updated = 更新時間
queries-copy-id = 複製 ID
queries-copied = 已複製
queries-prev = 上一頁
queries-next = 下一頁
queries-results-fetch-error = 無法從 { $origin } 載入結果。請檢查 HFS_BASE_URL 後再試一次。

queries-rail-heading = 資源類型
queries-rail-filter = 篩選類型

## Search — natural language & visual builder (#255)

search-heading = 搜尋資源
search-lede = 描述想找的內容，或手動建構查詢。兩種方式都會產生一段可以閱讀、修正並執行的 FHIR 搜尋查詢。
search-query-tag = 查詢
search-copy = 複製查詢

search-mode-label = 查詢撰寫方式
search-mode-nl = 自然語言
search-mode-builder = 視覺化建構器

search-nl-label = 描述搜尋內容
search-nl-placeholder = 描述想找的內容——例如：姓 Smith、1980 年後出生的病人
search-nl-hint = 送交語言模型的只有輸入的文字與本伺服器的搜尋參數，絕不包含病人資料。模型寫出的查詢會顯示在下方，供檢查後再執行。
search-nl-working = 轉換中…
search-nl-caveats = 請留意：
search-nl-unsupported = 本伺服器無法執行這樣的搜尋。請試著描述想找出的紀錄。

search-nl-example-1 = 65 歲以上、有糖尿病診斷的女性病人
search-nl-example-2 = 最近 30 天的 Observation，最新的排前面
search-nl-example-3 = 在 Boston General 仍進行中的 Encounter

search-setup-heading = 可使用自然語言搜尋
search-setup-body = 將白話描述轉換成 FHIR 搜尋查詢。此功能需要語言模型的 API 金鑰——伺服器會從環境變數讀取，金鑰絕不會傳到此頁面。在設定金鑰之前，請使用下方的視覺化建構器。
search-setup-key-placeholder = 你的 API 金鑰
search-setup-disable = 若要完全移除此功能——包括端點、頁面與這則提示——請設定 HFS_NL_SEARCH_ENABLED=false。
search-setup-docs = 閱讀操作說明

## Resource editor (#264)

editor-heading = 資源編輯器
editor-lede = 依據綱要編輯資源：可在任何深度新增綱要允許的任何元素——包括在任何可接受擴充的節點上新增擴充。
editor-title = 編輯資源
editor-view-label = 編輯方式
editor-view-form = 引導式表單
editor-view-json = JSON
editor-save = 儲存變更
editor-delete = 刪除
editor-remove = 移除此節點
editor-saved = 已儲存。
# Shared unsaved-changes tracker (#1240): the pill next to a Save button and
# the confirm shown for in-page closes (a modal, an addbox disclosure).
unsaved-changes = 未儲存的變更
unsaved-discard-confirm = 有尚未儲存的變更。要捨棄並關閉嗎？
editor-load-error = 無法載入該資源。
editor-load-not-found = 此伺服器上沒有 id 為 { $id } 的 { $type }，請確認 id 或返回清單。
editor-confirm-delete = 要刪除此資源嗎？此動作無法復原。
editor-invalid-json = 這不是有效的 JSON，因此無法以表單編輯。你的文字未被更動。
editor-source-hint = 直接編輯原始內容。切回引導式表單時會重新解析。

editor-add = 新增元素
editor-add-close = 關閉
editor-add-added = 已新增
editor-add-undo = 復原
editor-add-elements = 元素
editor-add-extensions = 擴充
editor-must-support-badge = MS
editor-binding-hint = 繫結至值集——代碼來自該值集；並顯示繫結強度
editor-legend-live = 輸入時即時檢查：結構、基數、必要繫結
editor-legend-save = 儲存時檢查：約束條件與術語
# ViewDefinition's own single-line legend (#843): Save stays permissive
# there, so promising a "checked on save" pass would be misleading — this
# names everything the guided form's per-keystroke pass actually covers,
# folding in the SQL-on-FHIR-specific checks the generic validator above
# does not run.
vd-form-legend-live = 輸入時即時檢查：結構、基數、必要繫結，以及 FHIRPath 語法／SQL on FHIR 規則
# The guided form's validity chip (#843), client-side only, while the JSON
# editor's text does not parse at all — short like the chip's other two
# states ("No issues.", "3 issues"), never the longer editor-invalid-json
# sentence.
vd-form-invalid-chip = 無效的 JSON
# SQL Query / SQL View's own three-line legend (#840/#1233): Save there
# gates the SQL on FHIR Library type and the SQL attachment, not the generic
# constraints/terminology promise `editor-legend-save` makes — a promise
# `HFS_VALIDATION_MODE` off (the default) would make false. The third line
# says where that attachment is actually edited, since this guided form
# never lists it (`hidden=["content"]`).
lib-form-legend-live = 輸入時即時檢查：結構、基數、必要繫結
lib-form-legend-save = 儲存時檢查：SQL on FHIR Library 類型與 SQL 附件
lib-form-legend-content = SQL 附件（content）不會列在此處：請在下方的 SQL 卡片中編輯
editor-deferred-badge = 儲存時
editor-deferred-hint = 儲存時會依值集驗證代碼（若已設定術語伺服器，選擇器中也會即時驗證）
editor-must-support-hint = Must-support：此 Profile 的使用方應能處理此元素
editor-add-filter = 篩選元素與擴充
editor-add-another = 再新增一個
editor-pick-type = 選擇類型…
editor-extension-url = 擴充 URL
editor-add-extension = 新增擴充

editor-valid = 沒有問題。
editor-issues = { $count ->
    [one] { $count }個問題
   *[other] { $count }個問題
}

editor-modifier-badge = 修飾用
editor-modifier-warning = 修飾用擴充（modifier extension）會改變此資源的意義。無法識別它的系統必須拒絕處理此資源。
editor-unknown-badge = 不在綱要中
editor-unknown-hint = 綱要未描述此元素。顯示在此是為了避免它被無聲地遺失，儲存時會保留。

editor-primitive-extension-badge = + 擴充
editor-primitive-extension-hint = 此值本身帶有擴充（JSON 中以 `_` 開頭的同層欄位）。儲存時會保留。

editor-collapse-all = 全部收合
editor-expand-all = 全部展開
json-view-toggle-fold = 切換 JSON 區段
editor-versions = 版本
editor-versions-none = 沒有先前的版本。
editor-versions-diff = 比較
editor-versions-all = 所有版本與比較

## Resources workspace (#282)

resources-heading = 資源
resources-lede = 瀏覽、搜尋、建立與編輯 FHIR 資源。可用自然語言搜尋或手動建構查詢，再開啟任一結果進行編輯。
resources-create = 建立新資源
resources-create-typed = 建立新的 { $type }
resources-create-invalid-type = 所選的 FHIR 版本中沒有此資源類型。請修正查詢，或從清單中選擇類型。
resources-create-not-advertised = 本伺服器不允許建立此資源類型。仍可搜尋它。
resources-create-schema-unavailable = 所選的 FHIR 版本中，此資源類型沒有編輯器綱要，因此 UI 無法安全地建立它。
resources-create-metadata-unavailable = 無法取得伺服器功能資訊。在 UI 能確認之前，建立功能維持停用。
resources-save-blocked = 請先修正驗證問題再儲存。
resources-save-invalid = JSON 無效——請先修正再儲存。
resources-edit-title = 編輯資源
resources-tab-edit = 編輯
resources-tab-history = 歷程
resources-types-heading = 資源類型
rail-all-types-heading = 全部類型
# #1078: a type rail count from a snapshot counted from recent writes, not yet
# reconciled with storage. Hover title and screen-reader text of the "≈" count.
rail-count-approximate = 約略值：依最近的寫入計算，尚未與儲存層核對。

queries-saved-group = 已儲存

nav-collapse = 收合選單
nav-main = 主導覽
nav-menu-close = 關閉導覽選單
nav-menu-open = 開啟導覽選單

batch-heading = 批次／交易
batch-lede = 上傳 FHIR Bundle，檢視它將執行的動作，對本伺服器執行，並查看每個項目的結果。
batch-upload = 上傳
batch-drop-hint = 將 Bundle JSON 檔案拖放到此處
batch-drop-browse = 或點擊以瀏覽檔案
ui-drop-tap = 點一下選擇檔案
batch-invalid-json = 該檔案不是有效的 JSON。
batch-not-a-bundle = 該 JSON 不是 FHIR Bundle。
batch-bad-type = 此處只能執行類型為 batch 或 transaction 的 Bundle。
batch-request = 請求
batch-entries = 個項目
batch-semantics-batch = 批次（batch）：各項目獨立執行——某一項目失敗不會中止或復原其他項目。
batch-semantics-transaction = 交易（transaction）：全有或全無——任一項目失敗，伺服器就會回復整個 Bundle。
batch-tab-actions = 動作
batch-tab-json = Bundle JSON
batch-no-body = （無內容——此項目僅指定資源位址）
batch-cancel = 取消
batch-execute = 執行
batch-plan-heading = 執行計畫
batch-done = 完成
batch-response-heading = 各動作結果
batch-sum-created = 已建立
batch-sum-updated = 已更新
batch-sum-other = 讀取／其他
batch-sum-failed = 失敗
batch-request-failed = 請求失敗。
batch-reading = 讀取 Bundle 中…
batch-executing = 執行中…
batch-read-failed = 無法讀取該檔案。

## Bulk Import workspace (#527)

bulk-import-title = 批次匯入
bulk-import-lede = 透過 Bulk Data $bulk-submit 操作，將預先整理的 FHIR 資料集送交資料接收方（Data Recipient）。
bulk-import-detail-lede = 此次提交的清單（manifest）、狀態與執行記錄。
bulk-import-new = 新增提交
bulk-import-create-title = 建立批次提交
bulk-import-field-name = 提交名稱
bulk-import-auth = 驗證方式
bulk-import-auth-none = 無
bulk-import-auth-none-hint = 不會送出 authorization 標頭。
bulk-import-auth-backend = 後端服務驗證（Backend services）
bulk-import-auth-backend-hint = 取得存取權杖後，以 Bearer 權杖的形式放在 authorization 標頭中送出。
bulk-import-field-client-id = Client ID
bulk-import-field-client-id-hint = 向資料接收方註冊本資料提供者，並取得 client ID。
bulk-import-field-token-url = Token URL
bulk-import-field-token-url-hint = 授權伺服器的 token 端點 URL。
bulk-import-jwks-hint = 請使用下列 JWKS URL，向接收方註冊本伺服器的公開金鑰：
bulk-import-test-auth = 測試驗證
bulk-import-test-auth-ok = 驗證成功。
bulk-import-create-submit = 送出
bulk-import-advanced = 進階選項
bulk-import-unavailable = 儲存後端未提供設定儲存區，因此無法儲存提交。
bulk-import-save-failed = 無法儲存此提交，詳細原因請見伺服器記錄。
bulk-import-submissions = 提交
bulk-import-records = 筆
bulk-import-col-name = 名稱
bulk-import-col-status = 狀態
bulk-import-col-created = 建立時間
bulk-import-col-destination = 目的地
bulk-import-empty = 尚無提交。建立一筆即可開始。
bulk-import-all = 所有提交
bulk-import-status-not-started = 尚未開始
bulk-import-status-in-progress = 進行中
bulk-import-status-stopped = 已停止
bulk-import-status-completed = 已完成
bulk-import-status-failed = 失敗
# Persistent banner on a submission whose last Abort / Mark completed never
# reached the Data Recipient (#968): the submission is still running and the
# button can simply be pressed again. { $detail } is the recipient's own
# untranslated diagnosis — an HTTP status and reason, or a transport error.
bulk-import-status-error = 上次的狀態變更未送達資料接收方，此提交維持不變——請再試一次。({ $detail })
# The same banner while the change is still queued (#998): the recipient
# never answered (as opposed to refusing), so the request is kept and re-sent
# from the status card's own refresh for as long as this page stays open.
bulk-import-status-pending = 上次的狀態變更未送達資料接收方；該請求已保留，只要此頁面保持開啟就會自動重送。({ $detail })
bulk-import-detail-recipient = 資料接收方
bulk-import-detail-id = 提交 ID
bulk-import-detail-submitter = 提交者
bulk-import-detail-created = 建立時間
bulk-import-detail-status = 狀態
bulk-import-detail-auth = 驗證方式
bulk-import-abort = 中止
bulk-import-mark-completed = 標記為完成
bulk-import-delete = 刪除
bulk-import-edit = 編輯
bulk-import-edit-title = 編輯提交
bulk-import-edit-submit = 儲存變更
bulk-import-field-manifest-url = Manifest URL
bulk-import-field-manifest-url-hint = 指向 Bulk Export Manifest 的 URL，其中包含預先整理的 FHIR 資料集。
bulk-import-field-output-format = 格式
bulk-import-field-output-format-hint = 清單中 Bulk Data 檔案的格式。
bulk-import-field-headers = 檔案請求標頭
bulk-import-field-headers-hint = 資料接收方請求資料檔案時應使用的 HTTP 標頭，每行一組「Name: value」。
bulk-import-log = 提交記錄
bulk-import-log-empty = 尚未送出任何內容。
bulk-import-field-submitter-system = 提交者 system
bulk-import-field-submitter-value = 提交者 value
bulk-import-field-submitter-hint = 必須與向資料接收方註冊的識別碼一致（需另行協調）。留空則使用自動產生的預設值。
bulk-import-processing = 處理中
bulk-import-processing-waiting = 正在等待接收方的第一份狀態回報…
bulk-import-result = 結果
bulk-import-result-finished = 處理完成時間：
bulk-import-result-outputs = 輸出檔案
bulk-import-result-errors = 錯誤檔案
ui-cancel = 取消
ui-close = 關閉
ui-combobox-selected-label = 已選取的項目
ui-combobox-remove = 移除
ui-combobox-added = 已加入
ui-combobox-removed = 已移除
ui-combobox-loading = 正在載入建議…
ui-combobox-results-updated = 可用的建議：
ui-combobox-error = 無法載入建議。請再試一次。
editor-orphans-title = 這些問題尚無對應欄位——請新增相關元素以修正
editor-too-large = 此文件過大，無法以引導式表單編輯。請在 JSON 檢視中編輯：輸入時仍會檢查，也可以儲存。
editor-too-large-issues = 此文件的前幾個問題
editor-hint-date = FHIR date：YYYY、YYYY-MM 或 YYYY-MM-DD
editor-hint-datetime = FHIR dateTime：YYYY、YYYY-MM、YYYY-MM-DD，或含時區的完整時間戳記（2024-05-17T14:30:00+02:00）
editor-hint-time = FHIR time：HH:MM:SS
editor-hint-instant = FHIR instant：含時區的完整時間戳記，例如 2024-05-17T14:30:00.000Z

## Subscriptions operator page (#580)

subs-title = 訂閱
subs-lede = 訂閱引擎的唯讀檢視：所有已註冊的訂閱、其通道、即時狀態與傳送計數。
subs-unavailable = 此伺服器未啟用訂閱引擎。
subs-unavailable-how = 以下列方式啟動 HFS 即可開啟：
subs-empty = 此租戶尚未註冊任何訂閱。
subs-card-failing = 失敗中
subs-card-failing-sub = 需要處理
subs-card-idle = 閒置
subs-card-idle-sub = 沒有客戶端
subs-card-active = 有效
subs-card-active-sub = 傳送中
subs-card-delivered = 24 小時內已傳送
subs-card-delivered-sub = { $rate }% 首次即成功
subs-card-delivered-none = 此期間內沒有傳送
subs-table-heading = 訂閱
subs-sort = 排序
subs-sort-status = 狀態
subs-sort-sent = 傳送最多
subs-sort-fails = 連續失敗
subs-col-subscription = 訂閱
subs-col-channel = 通道
subs-col-status = 狀態
subs-col-last24 = 最近 24 小時
subs-col-sent = 已傳送
subs-col-fails = 連續失敗
subs-state-active = 有效
subs-state-error = 錯誤
subs-state-idle = 0 個客戶端
subs-state-requested = 已請求
subs-state-off = 關閉

## Bulk Export workspace (#537)

bulk-export-title = 批次匯出
bulk-export-lede = 透過 FHIR Bulk Data $export 操作，將此伺服器的資料匯出為 NDJSON 檔案。
bulk-export-active-title = 匯出
bulk-export-new = 新增匯出
bulk-export-unavailable = 儲存後端未提供設定儲存區，因此無法追蹤匯出工作。
bulk-export-scope = 要匯出什麼？
bulk-export-scope-system = 全部
bulk-export-scope-system-hint = 整個伺服器——下方選取的每一種資源類型。
bulk-export-scope-patient = 病患
bulk-export-scope-patient-hint = 所有病患或僅限選取的病患，連同屬於他們的記錄。不含與病患無關的資料。
bulk-export-scope-group = 群組
bulk-export-scope-group-hint = 僅限已定義的世代（cohort）成員。
bulk-export-field-group-id = Group ID
bulk-export-field-group-id-hint = 群組範圍必填：要匯出的 FHIR Group 的 id。
bulk-export-field-patients = 病患
bulk-export-field-patients-placeholder = 搜尋病患
bulk-export-field-patients-hint = 可依姓名、姓氏或精確識別碼搜尋。留空則匯出所有病患。
bulk-export-field-patients-fallback-placeholder = 病患 FHIR ID
bulk-export-field-patients-fallback-hint = 輸入精確的 FHIR 邏輯 ID，以逗號或換行分隔。留空則匯出所有病患。
bulk-export-field-patients-id-only-hint = 依精確的 FHIR ID 搜尋。留空則匯出所有病患。
bulk-export-patient-options-empty = 找不到符合的病患。
bulk-export-patient-invalid = 僅可輸入有效的 Patient 邏輯 ID，以逗號或換行分隔。
bulk-export-field-name = 名稱
bulk-export-field-name-placeholder = 2024 年糖尿病登錄
bulk-export-name-required = 請輸入此匯出的名稱。
bulk-export-types = 資源類型
bulk-export-all-resources = 所有資源
bulk-export-narrow = 縮小範圍
bulk-export-field-elements = FHIR 元素
bulk-export-field-type-filter = 類型篩選
bulk-export-field-since = 起始時間
bulk-export-since-all = 全部時間
bulk-export-since-day = 最近 1 天
bulk-export-since-week = 最近 7 天
bulk-export-since-month = 最近 4 週
bulk-export-since-custom = 自訂
bulk-export-field-since-custom = 自訂 instant
bulk-export-since-invalid = 請輸入有效的 FHIR instant，例如 2026-08-01T00:00:00Z。
bulk-export-field-until = 結束時間
bulk-export-field-until-hint = 選填的上限。RFC 3339 格式，例如 2026-08-01T00:00:00Z。
bulk-export-until-before-since = 結束時間不得早於起始時間。
bulk-export-window-since = 起始
bulk-export-window-until = 結束
bulk-export-start = 開始匯出
bulk-export-clear = 清除
bulk-export-files-count = { $count ->
    [one] { $count }個檔案
   *[other] { $count }個檔案
}
bulk-export-summary-count = { $count ->
    [one] { $count }筆匯出
   *[other] { $count }筆匯出
} · { $running }筆執行中
bulk-export-none = 尚無匯出。使用「新增匯出」來開始。
bulk-export-status-in-progress = 進行中
bulk-export-status-complete = 已完成
bulk-export-status-failed = 失敗
bulk-export-status-cancelled = 已取消
bulk-export-progress = 進度
bulk-export-progress-waiting = 正在等待第一份狀態回報…
bulk-export-writing = 正在寫入 { $name }
bulk-export-types-progress = { $done } / { $total } 種類型
bulk-export-files = 檔案
bulk-export-finished-in = 耗時
bulk-export-error = 錯誤
bulk-export-cancel = 取消
bulk-export-cancel-refused = 伺服器拒絕取消：
bulk-export-retry = 重試
bulk-export-download-all = 下載所有資源
bulk-export-download-all-aria = 下載 { $name } 的所有資源
bulk-export-delete = 刪除
bulk-export-delete-aria = 刪除匯出 { $name }
bulk-export-delete-warning = 確定要從伺服器刪除 { $name } 及其輸出檔案嗎？此動作無法復原。
bulk-export-delete-confirm = 刪除匯出
bulk-export-delete-cancel = 保留匯出
bulk-export-delete-error = 無法安全地刪除此匯出。其卡片已保留，可再試一次。

# CapabilityStatement page (#653)
cap-title = 能力聲明（CapabilityStatement）
cap-lede = 此伺服器目前針對所選租戶與 FHIR 版本所支援的功能——即時由/metadata 組成。
cap-summary-heading = 伺服器摘要
cap-summary-description = 說明
cap-summary-url = 基底 URL
cap-summary-fhir-version = FHIR 版本
cap-summary-status = 狀態
cap-summary-kind = 種類
cap-summary-date = 日期
cap-summary-formats = 格式
cap-interactions-heading = 系統層級互動
cap-transaction-note = 因為目前的後端支援原子交易，所以會宣告 transaction；batch 則一律可用。
cap-role-matrix = 檢視後端角色矩陣。
cap-operations-heading = 操作
cap-col-operation = 操作
cap-col-definition = 定義
cap-resources-heading = 各資源的功能
cap-filter-placeholder = 篩選類型…
cap-col-type = 類型
cap-col-interactions = 互動
cap-col-search-params = 搜尋參數
cap-col-includes = _include
cap-col-revincludes = _revinclude
cap-resources-empty = 沒有符合篩選條件的資源類型。
cap-raw-toggle = 原始 CapabilityStatement (JSON)
cap-raw-load = 開啟純文字 JSON
cap-raw-loading = 正在載入語法標示的 JSON…
cap-raw-plain = 純文字 JSON 備援。JavaScript 可用時會逐步載入語法標示。
cap-json-load-error = 無法載入此 JSON 區段。請收合後再展開以重試。
cap-json-truncated = 顯示已截斷
cap-json-path-too-deep = 已達最大展開深度
cap-json-pagination-label = JSON 項目
cap-json-page-prev = 上一頁
cap-json-page-next = 下一頁
cap-json-collapse-all = 全部收合
cap-json-expand-all = 全部展開
cap-json-expanding = 正在展開可見的 JSON…
cap-json-expand-complete = 所有 JSON 已展開。
cap-json-expand-partial = 已在安全上限內展開目前的頁面，其餘節點維持收合。
cap-json-limit-reached = 已達 JSON 顯示上限。請先收合其他分支再載入更多。
cap-json-expand-error = 無法展開 JSON 樹。已保留目前的檢視，請再試一次。
cap-unavailable = 無法從伺服器取得 CapabilityStatement——啟用驗證時，自我呼叫可能需要對外權杖。

## Generic JSON fold labels (#898) — used by raw response folds in HTS-UI.
## The cap-* keys above are kept for CapabilityStatement specifically.
json-fold-loading = 正在載入 JSON…
json-fold-load-error = 無法載入此 JSON 區段。請收合後再展開以重試。
json-fold-open-plain = 開啟純文字 JSON
json-fold-plain = 純文字 JSON 備援。JavaScript 可用時會逐步載入語法標示。

## SQL on FHIR section stubs (#649)


sql-vd-title = ViewDefinition
sql-vd-lede = 撰寫並管理 SQL on FHIR 執行時用來攤平資源的 ViewDefinition。

sql-queries-title = SQL 查詢
sql-queries-lede = 對 ViewDefinition 產出的平面資料表執行臨時 SQL。結果會隨輸入即時更新。

sql-views-title = SQL 檢視表
sql-views-lede = 供其他查詢與匯出選取的具名檢視表。只需定義一次 SQL；其產出的欄位就會成為所有人都能使用的資料表。

sql-export-title = SQL 匯出
sql-export-lede = 將已儲存的 ViewDefinition、SQL 查詢與 SQL 檢視表作為長時間執行的$sql-export 工作執行，並下載輸出檔案。
sql-export-active-title = SQL 匯出

## View Definitions workspace (#649)

vd-new = 建立新項目
vd-new-title = 新增 ViewDefinition
vd-rail-label = ViewDefinition 清單
vd-rail-heading = ViewDefinition
vd-rail-all-heading = 所有 ViewDefinition
vd-filter = 篩選檢視表
vd-none = 尚無 ViewDefinition。
vd-empty-lede = 使用「建立新項目」建立第一個 ViewDefinition。
vd-degraded = 無法載入 ViewDefinition 清單。
vd-saved = 已儲存。
vd-run-failed = 無法執行此檢視表。
vd-save = 儲存
vd-duplicate = 複製
sql-duplicate-read-failed = 複製前無法檢查現有的成品：{ $reason }
sql-duplicate-incomplete = 無法檢查所有現有的成品。副本未儲存；請待目錄可完整讀取後再試。
vd-delete = 刪除
vd-delete-confirm = 確定要刪除 ViewDefinition「{ $name }」嗎？此操作無法復原。
vd-delete-failed = 無法刪除此 ViewDefinition。
vd-json-heading = 定義(JSON)
vd-run-hint = 輸入時即時執行 — 結果依據目前的定義，無論是否已儲存
vd-results-heading = 結果
vd-results-empty = 此檢視表未產生任何資料列。
# #752: the $sql-run preview's row/duration meta, shared by the page's own
# render and the `/run` fragment endpoint.
vd-results-meta = { $rows } 列 · { $ms } ms
# #752: the results meta after a failed run — the previous table stays on
# screen, relabelled.
vd-results-stale = 上次成功執行的結果
vd-pagination-label = ViewDefinition 分頁
vd-page-prev = 上一頁
vd-page-next = 下一頁

## ViewDefinition lint messages and fixes (#821): the `/lint` handler's own
## localization of `helios_sof::lint::Diagnostic` — code + args here, never
## `Diagnostic.message` (English-only, unlocalized) itself. `vd-lint-*` keys
## are named after `DiagnosticCode`'s own kebab-case wire form; a
## `missing-required`/`wrong-type` diagnostic from a constant's value[x]
## choice carries `$variant` ("missing"/"multiple") instead of the generic
## `$key`/`$expected`+`$found` args, selected on below. `vd-fix-*` keys label
## one `Fix` each, shown next to the diagnostic as a one-click action.
vd-lint-not-a-view-definition = 不是 ViewDefinition：實際為 { $found }
vd-lint-unknown-key = 未知的鍵「{ $key }」
vd-lint-missing-required = { $variant ->
    [missing] constant必須設定且僅設定一個值
   *[other]缺少必要的鍵「{ $key }」
}
vd-lint-wrong-type = { $variant ->
    [multiple] constant只能設定一個值
   *[other]預期為{ $expected }，實際為{ $found }
}
vd-lint-empty-required = 必要的鍵「{ $key }」不得為空
vd-lint-duplicate-column-name = 重複的 column 名稱「{ $name }」
vd-lint-multiple-iteration-directives = 一個 select 最多只能設定 forEach、forEachOrNull、repeat 其中之一（實際為 { $keys }）
vd-lint-select-without-output = 一個 select 至少必須包含 column、select 或 unionAll 其中之一
vd-lint-fhirpath-syntax = FHIRPath 語法錯誤：{ $detail }
vd-lint-undeclared-constant = 未宣告的 constant「%{ $name }」
vd-lint-unknown-resource-type = 未知的資源類型「{ $found }」
vd-fix-rename-key = 重新命名為「{ $to }」
vd-fix-remove-key = 移除「{ $key }」
vd-fix-set-string = 設為「{ $value }」

## ViewDefinition completion (#821): `vd-editor.js` reads this once off
## `#vd-editor-grid`'s own `data-msg-required` — the marker a required
## structural key's completion item carries, appended to its `detail` text
## client-side (never sent by `/complete` itself, which is not locale-aware).
vd-complete-required = 必填

## ViewDefinition editor save-with-errors confirmation (#821): `vd-editor.js`
## picks whichever of these renders `#vd-editor-grid`'s own
## `data-msg-save-errors-one`/`-other` and substitutes the real count for the
## literal `{count}` marker below, itself the value `$count` was given —
## `window.confirm`'s own text has no locale of its own, so this is the only
## way to translate it. Shown only when submitting as Save (not Duplicate)
## while the most recently completed lint pass still has at least one error.
vd-save-with-errors-one = 此 ViewDefinition 仍有 { $count } 個錯誤。仍要儲存嗎？
vd-save-with-errors-other = 此 ViewDefinition 仍有 { $count } 個錯誤。仍要儲存嗎？

## $sql-run results partial (#752): shared by the View Definitions, SQL
## Queries, and SQL Views playgrounds (#839).

sql-run-export = 匯出為檔案

## SQL Queries / SQL Views workspaces (#649, editor-first layout #839)

sql-queries-new-title = 新增 SQL 查詢
sql-views-new-title = 新增 SQL 檢視表
sql-queries-rail-all-heading = 所有 SQL 查詢
sql-views-rail-all-heading = 所有 SQL 檢視表
# The title row's `.tag--type` chip (#839) — one document's type, singular,
# distinct from the *-title keys above (the collection's own plural name).
sql-queries-chip = SQL 查詢
sql-views-chip = SQL 檢視表
sql-queries-filter = 篩選查詢
sql-views-filter = 篩選檢視表
sql-queries-rail-empty = 尚無查詢。
sql-views-rail-empty = 尚無檢視表。
sql-queries-empty-title = 尚無 SQL 查詢
sql-views-empty-title = 尚無 SQL 檢視表
sql-queries-empty-lede = 使用「建立新項目」撰寫第一個查詢。它會對所有有效 ViewDefinition 的平面資料表執行。
sql-views-empty-lede = 使用「建立新項目」定義第一個檢視表。其欄位會成為其他查詢與匯出可選取的資料表。
sql-queries-editor-heading = SQL
sql-views-editor-heading = 檢視表定義(SQL)
sql-queries-results-heading = 結果
sql-views-results-heading = 預覽
sql-queries-run-failed = 無法執行此查詢。
sql-views-run-failed = 無法執行此檢視表。
lib-degraded = 無法載入 Library 清單。
# The SQL card's "runs as you type" legend (#839) — shared verbatim by SQL
# Queries and SQL Views, unlike the headings/failure prefix above.
lib-run-hint = 輸入時即時執行 — 結果依據目前的 SQL，無論是否已儲存
# The SQL card's own notice (#1233), shown next to the legend above only
# while the Details JSON's `application/sql` attachment does not decode
# (invalid base64, non-UTF-8 bytes, or a missing `data`) — the card keeps
# showing its last readable text rather than clearing it, and typing there
# repairs the attachment. `sql-library-sync.js` is the only thing that ever
# shows it; the server always paints it hidden.
lib-sql-attachment-unreadable = SQL 附件無法讀取：SQL 卡片保留最後可讀取的內容；在此輸入即可修復
lib-delete-confirm = 確定要刪除「{ $name }」嗎？此操作無法復原。
lib-delete-failed = 無法刪除此 Library。
# Details section (#840): the full stored Library (SQL attachment
# included, #1233), edited as JSON (left) and through the guided form
# (right).
lib-details-heading = 詳細資料
lib-details-json-heading = Library (JSON)
lib-details-json-note = SQL 附件(content[].data)是此文件的一部分。下方的 SQL 卡片編輯的是同一個附件。
# Shown only for `?lib=new`, under the Details heading — closes the #839
# follow-up asking for a hint about the starter's `change-me` placeholder.
lib-details-new-lede = 請重新命名，並將 relatedArtifact[0]指向一個實際存在的 ViewDefinition。
# The Save gate (#840): rejects a document whose `type.coding` names the
# other kind's code (a sql-view saved from SQL Queries, or the reverse),
# which would otherwise silently vanish it from the rail it was just edited
# on. `$code` is the route's own expected code ("sql-query"/"sql-view").
lib-save-wrong-kind = 此 Library 的 SQL on FHIR 類型必須是「{ $code }」才能在此儲存。
# The Save gate's SQL View counterpart (#841): the SQLView profile
# fixes `Library.parameter` to 0..0, so a non-empty declaration is rejected
# the same way the wrong `type.coding` above is. The identical text also
# backs the `/run` fragment's own pre-`$sql-run` check for the same case —
# one message, two call sites.
lib-save-view-parameters = SQL 檢視表不能宣告參數（SQLView profile，Library.parameter 0..0）。請在「詳細資料」中移除 parameter[]。

## Parameters card (#841, SQL Query only)

lib-params-heading = 參數
lib-params-meta = 宣告於 Library · 下方的值僅用於本次執行
lib-params-empty = 尚未宣告任何參數。可在此處或「詳細資料」中新增。
# `$name` is the bare placeholder name, without its leading `:` — both
# messages below add it themselves so a translation can place it anywhere
# in the sentence.
lib-params-hint = SQL 中使用了:{ $name }，但 Library 上未宣告。
lib-params-declare = 宣告:{ $name }
lib-params-add-toggle = 新增參數
lib-params-add-name-label = 名稱
lib-params-add-type-label = 類型
lib-params-add-submit = 新增
# `add-parameter`'s own validation messages (#841) — type codes
# (`string`, `integer`, …) are never translated.
lib-params-add-invalid-name = 參數名稱必須符合 ^[A-Za-z][A-Za-z0-9_]*$
lib-params-add-duplicate = 已宣告名為 { $name } 的參數
lib-params-add-unknown-type = 未知的參數類型
# The live-run "waiting for a value" notice (#841): `$names` is
# already comma-joined with each name's own leading `:` by the caller (one
# name, or several), since a Fluent list can't format an arbitrary-length
# collection on its own.
lib-run-waiting = 正在等待 { $names } 的值 — 下方結果來自上次成功的執行。

# The unknown-table lint's own live-run notice (#842/04): the SQL reads a
# table no declared `relatedArtifact[depends-on]` label names, so `$sql-run`
# is never called. `lib-run-unknown-table` is the *first* unknown table's
# own full sentence (the notice's own banner text when there is only one);
# `lib-run-unknown-table-more` is the short form every additional table
# (and every table's own hover tooltip in the editor) uses instead. `$line`
# is the table's own 1-based line number.
lib-run-unknown-table = 未知的資料表 { $name } — 第 { $line } 行。請在「讀取來源」中宣告或修正名稱。SQL 未變更；下方結果來自上次成功的執行。
lib-run-unknown-table-more = 未知的資料表 { $name } — 第 { $line } 行。

## Tables panel (#842, both kinds) — Reads from / Used by / Columns

lib-tables-heading = 讀取來源
# The `<code>` cell's own placeholder for a `relatedArtifact[depends-on]`
# entry with no `label` at all — a malformed document, most commonly one
# hand-edited in Details.
lib-tables-no-alias = (無標籤)
lib-tables-empty = 尚未宣告任何資料表。
# The resolved-target chip text. "SQL View" reuses `sql-views-chip` — the
# same chip the title row and *Used by* already show for that kind.
lib-tables-kind-view-definition = ViewDefinition
lib-tables-target-not-found = 找不到
lib-tables-target-not-found-detail = 沒有任何 ViewDefinition 或 SQL 檢視表對應到 { $resource }。請在「詳細資料」中修正 canonical URL 或移除此列。
lib-tables-target-not-a-table = 不是資料表
lib-tables-target-not-a-table-detail = 只能讀取 ViewDefinition 或 SQL 檢視表。
lib-tables-target-unresolved = 未查詢
lib-tables-target-unresolved-detail = 只會查詢前 { $max } 個不同的相依項目。
lib-tables-target-withheld-detail = { $resource } 不是已儲存的 ViewDefinition 或 SQL View。要在術語伺服器上檢查它，需要同時搜尋 ValueSet 與 ConceptMap 的權限，而此工作階段沒有。
lib-tables-add-table-label = 資料表
# The always-visible add row's own search field placeholder (#1238).
lib-tables-add-table-placeholder = 新增資料表…
lib-tables-add-table-fallback-placeholder = ViewDefinition/{"{"}id{"}"} 或 Library/{"{"}id{"}"}
lib-tables-alias-label = 別名
lib-tables-add-submit = 新增
# The add row's own single help line (#1238) — the only hint the row
# carries; the combobox's own `hint`/`fallback-hint` are passed empty.
lib-tables-add-hint = 搜尋 ViewDefinition 或 SQL 檢視表；別名預設為其名稱。
# `add-table`'s own validation messages (#842), in the order they are
# checked.
lib-tables-add-error-required = 請選擇一個 ViewDefinition 或 SQL 檢視表
lib-tables-add-error-alias-required = 別名為必填
lib-tables-add-error-alias-invalid = 別名必須符合 ^[A-Za-z][A-Za-z0-9_]*$
lib-tables-add-error-alias-duplicate = 別名 { $alias } 已宣告
# The *Add table* combobox's own "no matches" result message
# (`partials/lookup_options.html`), mirroring `bulk-export-patient-options-
# empty`/`sql-export-group-options-empty` for the two existing pickers.
lib-tables-options-empty = 沒有符合的項目。
# The unknown-table lint's own row (#842/04): a table the SQL reads that no
# dependency declares, appended after every resolved row.
lib-tables-unknown = 未知的資料表
lib-tables-unknown-detail = SQL 中有使用但未宣告。請選擇一個 ViewDefinition 或 SQL 檢視表，或修正名稱。
lib-tables-declare = 宣告 { $name }
# The row's own visible *Declare* button text (#1238) — the accessible
# name carries the table's own name instead (`lib-tables-declare`).
lib-tables-declare-short = 宣告
# The row's own icon *Remove* button's accessible name (#1238) — `$alias`
# is the alias exactly as the `<code>` cell shows it, including the
# `lib-tables-no-alias` placeholder when the row has none.
lib-tables-remove-row = 移除 { $alias }

lib-used-by-heading = 被引用於
lib-used-by-empty = 尚無任何項目使用它。
lib-used-by-export-kind = SQL 匯出

lib-columns-heading = 欄
lib-columns-meta-query = 查詢的產出欄位
lib-columns-meta-view = 檢視表的產出欄位
lib-columns-empty-query = 執行查詢以查看其欄位。
lib-columns-empty-view = 執行檢視表以查看其欄位。
lib-columns-col-name = 欄
lib-columns-col-type = 類型
lib-columns-col-from = 來源

## SQL Export pages (#649, #833)

export-start-failed = 無法啟動匯出。
export-format = 輸出格式
export-start = 開始匯出

## SQL Export builder — create form (#834)

sql-export-name-placeholder = 每月病人平面檔
sql-export-subjects-legend = 要匯出什麼？
sql-export-subjects-heading = 匯出項目
sql-export-filter-all = 全部
sql-export-filter-view-definitions = ViewDefinition
sql-export-filter-queries = 查詢
sql-export-filter-views = 檢視表
sql-export-filter-subjects = 篩選匯出項目
sql-export-select-all = 全選
sql-export-col-subject = 項目
sql-export-col-kind = 種類
sql-export-col-status = 狀態
sql-export-selected-count = 已選取 { $selected }／{ $total } 個
sql-export-format-ndjson-hint = 每列一個 JSON 物件，適合串流進資料管線。
sql-export-format-csv-hint = 標題列加上每列一行，任何試算表都能開啟。
sql-export-format-json-hint = 每個輸出為單一 JSON 陣列，最容易人工檢視。
sql-export-format-parquet-hint = 欄式且具型別，最適合分析引擎。
sql-export-empty-heading = 目前沒有可匯出的項目
sql-export-empty-body = 所有已儲存的 ViewDefinition、SQL 查詢與 SQL 檢視表都會在此列為匯出項目。請先建立一個。
sql-export-filter-empty = 沒有符合的項目

## SQL Export builder — "Narrow it down" and "Advanced" (#836)

sql-export-narrow-title = 縮小範圍
sql-export-narrow-meta = 選填 — 留空則匯出全部
sql-export-field-patients = 病人
sql-export-field-patients-placeholder = 搜尋病人
sql-export-field-patients-hint = 依名字、姓氏或精確識別碼搜尋。留空則匯出所有病人。
sql-export-field-patients-fallback-placeholder = Patient FHIR ID
sql-export-field-patients-fallback-hint = 輸入精確的 FHIR 邏輯 ID，以逗號或換行分隔。留空則匯出所有病人。
sql-export-field-patients-id-only-hint = 依精確的 FHIR ID 搜尋。留空則匯出所有病人。
sql-export-field-groups = 群組
sql-export-field-groups-placeholder = 搜尋群組
sql-export-field-groups-hint-r4 = 依精確的 FHIR ID 或識別碼搜尋。
sql-export-field-groups-hint-r5 = 依名稱、精確的 FHIR ID 或識別碼搜尋。
sql-export-field-groups-fallback-placeholder = Group FHIR ID
sql-export-field-groups-fallback-hint = 輸入精確的 FHIR ID 或識別碼，以逗號或換行分隔。
sql-export-group-options-empty = 找不到符合的群組。
sql-export-field-since = 起始時間
sql-export-since-all = 全部時間
sql-export-since-day = 最近 1 天
sql-export-since-week = 最近 7 天
sql-export-since-month = 最近 4 週
sql-export-since-custom = 自訂
sql-export-field-since-custom = 自訂時間點
sql-export-since-invalid = 請輸入有效的 FHIR instant，例如 2026-08-01T00:00:00Z。
sql-export-patient-invalid = 只能輸入有效的 Patient 邏輯 ID，以逗號或換行分隔。
sql-export-group-invalid = 只能輸入有效的 Group 邏輯 ID，以逗號或換行分隔。
sql-export-advanced = 進階
sql-export-field-tracking-id = 追蹤 ID
sql-export-field-tracking-id-hint = 會以 clientTrackingId 回傳在完成清單（manifest）中。
sql-export-tracking-id-too-long = 追蹤 ID 不得超過 200 個字元。
sql-export-field-header = 包含標題列
sql-export-field-header-hint = （僅限 CSV — 其他格式會忽略）

## Active SQL Exports list and job cards (#833)

sql-export-new = 新增 SQL 匯出
sql-export-unavailable = 儲存後端未提供設定儲存區，因此無法追蹤 SQL 匯出工作。
sql-export-none = 尚無 SQL 匯出。請使用「新增 SQL 匯出」開始。
sql-export-store-error = 匯出已啟動，但無法加入此清單。工作 ID：
sql-export-summary-count = { $count ->
    [one] { $count }個匯出
   *[other] { $count }個匯出
} · { $running }個執行中
sql-export-select-subject = 請至少選取一個匯出項目。
sql-export-unknown-subject = 一或多個選取的項目已不存在。請重新整理頁面後再試。
sql-export-cancelled-reason = 伺服器已不認得此工作
sql-export-status-in-progress = 進行中
sql-export-status-complete = 已完成
sql-export-status-failed = 失敗
sql-export-status-cancelled = 已取消
sql-export-view-files = 檢視檔案
sql-export-cancel = 取消
sql-export-retry = 重試
sql-export-run-again = 再次執行
sql-export-remove = 從清單移除
sql-export-more-actions = 更多動作
sql-export-copy-job-id = 複製工作 ID
sql-export-copied = 已複製
sql-export-progress-waiting = 等待第一次狀態回報…
sql-export-writing = 正在寫入 { $name }
sql-export-subjects-progress = { $total ->
    [one]已完成{ $done }／{ $total }個項目
   *[other]已完成{ $done }／{ $total }個項目
}
sql-export-started = 開始於
sql-export-finished-in = 耗時
sql-export-cancelled-at = 取消於
sql-export-status-unavailable = 狀態無法取得
sql-export-format-ndjson = NDJSON
sql-export-format-csv = CSV
sql-export-format-json = JSON
sql-export-format-parquet = Parquet
sql-export-subjects-count = { $count ->
    [one] { $count }個項目
   *[other] { $count }個項目
}
sql-export-kind-view-definition = { $count ->
    [one] { $count }個ViewDefinition
   *[other] { $count }個ViewDefinition
}
sql-export-kind-sql-query = { $count ->
    [one] { $count }個SQL查詢
   *[other] { $count }個SQL查詢
}
sql-export-kind-sql-view = { $count ->
    [one] { $count }個SQL檢視表
   *[other] { $count }個SQL檢視表
}
sql-export-files-count = { $count ->
    [one] { $count }個檔案
   *[other] { $count }個檔案
}

## Job detail page (#835)

sql-export-detail-finished = 完成於
sql-export-detail-failed = 失敗於
sql-export-detail-cancelled = 取消於
sql-export-detail-started = 開始於
sql-export-detail-after = 耗時
sql-export-failure-subject = 匯出停止於項目
sql-export-failure-generic = 匯出失敗：
sql-export-detail-job-heading = 工作
sql-export-detail-field-job-id = 工作 ID
sql-export-detail-field-format = 格式
sql-export-detail-field-started = 開始時間
sql-export-detail-field-duration = 耗時
sql-export-detail-field-subjects = 匯出項目
sql-export-detail-header-included = 含標題列
sql-export-detail-header-omitted = 不含標題列
sql-export-detail-outputs-heading = 輸出檔案
sql-export-detail-col-output = 輸出
sql-export-detail-col-subject = 項目
sql-export-detail-col-files = 檔案
sql-export-detail-outputs-empty = 此工作未產生任何輸出檔案。

## #837: per-SQL-Query parameter values on the SQL Export builder
sql-export-param-count = { $count ->
    [one] { $count }個參數
   *[other] { $count }個參數
}
sql-export-param-required = 此值為必填。
sql-export-param-type-mismatch = 需要 { $type } 類型的值。
sql-export-param-required-chip = 必填
sql-export-toggle-values = 顯示或隱藏值
sql-export-values-missing-one = 缺少 { $count } 個值
sql-export-values-missing-other = 缺少 { $count } 個值

## partials/sql_parameter_fields.html (#837) — shared with the SQL Query
## page's own parameter form
sql-param-default = 預設值

## HTS administrative UI (crates/hts-ui) — Phase 1 scaffold stubs
##
## Keys for the HTS UI follow the convention hts-<page>-<role>-<control>. These stubs cover the base layout, sidebar
## nav, and the dashboard scaffold placeholder rendered by the Phase 1 blocker
## slice. They must be kept in parity with es/de/main.ftl.

-hts-app-name = MedWeave 術語伺服器




## Dashboard rows (row headings are visually hidden — they're for screen readers).


## Dashboard tiles.


## Home request-rate chart (design doc §7.1). Plots a rate differenced from
## the cumulative `/metrics` counters, sampled only while this page is open,
## so several honest "nothing to draw" states need their own copy.


## /health `status` values, keyed for translation.


## Degraded banner (design doc §7 header contract).


## Dialect chip (topbar, session-wide displayLanguage / Accept-Language per §7.1).


## OperationOutcome partial (shared, design doc §7 / §11).


## HTS Slice B — CodeSystem browser + detail with embedded workbench
## (design doc §7.2 + §7.3). Every key here has a peer in es/de/main.ftl.

## CodeSystem status pills (used by browser rows and detail header).


## CS browser page.


## Phase 5 — HTS search-form shared strings (used by CS / VS / CM browsers).


## CS detail page.


## CS $lookup form + result labels.


## CS $validate-code form + result labels.


## CS $subsumes form + result labels.


## Shared workbench chrome (reused by Slice C/D/E workbenches).


## Additional degraded reason for CS-read 404s (design doc §7.3 states matrix).


## HTS Slice C — ValueSet browser + detail with embedded $expand workbench
## (design doc §7.4 + §7.4.1). Every key here has a peer in es/de/main.ftl.

## ValueSet status pills.


## VS browser page.


## VS detail page.


## VS $expand form + result labels.


## HTS Slice D — ConceptMap browser + detail with embedded $translate
## workbench (design doc §7.5). Every key here has a peer in
## es/de/main.ftl.

## ConceptMap status pills.


## CM browser page.


## CM detail page.


## CM $translate form + result labels.


## HTS Slice E -- standalone Operations workbench (design doc s7.6).
## Every user-visible string on `/ui/hts/operations` resolves to a key
## in this section. Keys have peers in es/de/main.ftl (parity gated by
## the fluent-key inventory test).

## Shell.

## Op selector labels -- one per OperationKind slug.

## CS $lookup widening (Slice E adds useSupplement to the Slice B set).

## CS $validate-code widening.

## CS $subsumes standalone (heading + outcomes already live in Slice B).

## VS $expand widening (adds designation chip).

## VS $validate-code (new op in Slice E).

## CM $translate standalone (base keys already live in Slice D).

## $closure workbench (new op in Slice E).

## batch-validate workbench (new UI-fabricated op in Slice E).

## Slice F — standalone Import page (design doc §7.7).
##
## Shell + upload form + status region for POST /import. All strings
## live under `hts-import-*`; `hts-nav-import` above is the sidebar
## label reused from the Phase 1 stub set.



## Slice G — standalone Diagnostics page (design doc §7.9).
##
## Stacked-card view over CapabilityStatement, TerminologyCapabilities,
## /health, and /metrics — mirrors HFS's Capability Statement page.
## A failing source renders an `hts-degraded-reason-*` warning notice
## inside its own card; the other cards stay readable.






## HTS detail pages -- V3 compact header (#551 Slice B/C/D layout pass).
## Shared chip-row and disclosure labels for the CodeSystem / ValueSet /
## ConceptMap detail pages, plus the result-panel headings and the two
## honesty footnotes (tree pager, reverse-mode originMap).






## Bearer-only authentication (#1560): auth is on, no browser sign-in configured
auth-admin-scope = 此頁面管理整個伺服器的租戶與大量匯入提交。你的登入不包含具備所需權限的系統範圍（檢視需 system/*.r、建立需 system/*.c、刪除需 system/*.d），因此請求已被拒絕。
auth-admin-tenant-bound = 此頁面管理整個伺服器的租戶與大量匯入提交。你的登入綁定於單一租戶，因此無論持有哪些範圍，都無法管理伺服器。請使用不帶租戶聲明的系統層級帳號登入。
auth-unverified-session = 此伺服器無法驗證你登入的存取權杖，因此無法判斷你可檢視的租戶，此頁面已被拒絕。請登出後重新登入；若問題持續，請管理員檢查伺服器的權杖驗證設定（簽發者、受眾與簽章金鑰）。
auth-login-unavailable = 登入失敗：此伺服器無法完成登入。問題出在伺服器，而不是你的請求。請稍後再試；若問題持續，請管理員檢查伺服器記錄。
auth-tenant-claim-refused = 你的登入已驗證，但存取權杖所指定的租戶不是此伺服器能服務的租戶（該聲明格式錯誤，或指向保留給內部使用的租戶），因此此頁面已被拒絕。請管理員檢查身分提供者為你的帳號簽發的租戶聲明。
auth-bearer-only = 此伺服器已啟用身分驗證，但未設定瀏覽器登入。從瀏覽器呼叫 FHIR API 的頁面——資源、批次／交易、已儲存的查詢與偏好設定——會被以 401 拒絕。請設定 HFS_UI_LOGIN_CLIENT_ID 以啟用登入，或直接以 bearer token 使用 API。
batch-sign-in-required = 此伺服器未設定瀏覽器登入，因此本頁面無法為請求進行身分驗證。請設定 HFS_UI_LOGIN_CLIENT_ID，才能從此處執行 bundle。
batch-too-large = 此 bundle 超過伺服器可接受的大小。請將其拆成較小的 bundle，或提高伺服器的 HFS_MAX_BODY_SIZE。

## 批次 / 交易：貼上模式與用戶端檢查 (p1-ui)
batch-mode-label = Bundle 輸入方式
batch-mode-file = 上傳檔案
batch-mode-paste = 貼上 JSON
batch-paste-label = Bundle JSON
batch-paste-placeholder = 在此貼上 batch 或 transaction Bundle…
batch-paste-hint = 輸入時即時檢查；每個問題都會標示行號與欄號。
batch-format = 格式化
batch-format-failed = 請先修正 JSON 語法錯誤再格式化。
batch-continue = 檢視執行計畫
batch-check-ok = 未發現問題。
batch-check-errors = 錯誤
batch-check-warnings = 警告
batch-check-by-method = 依方法
batch-check-by-type = 依資源類型
batch-check-entries = 共 %count% 個項目
batch-check-blocked = 請修正錯誤後再繼續；警告不會阻擋送出。
batch-check-at = 第 %line% 行，第 %col% 欄

## 共用 Bundle 檢查 (bundle-check.js)。%name% 佔位符由瀏覽器填入。
bundle-check-empty = 尚無內容可檢查：請貼上或上傳 Bundle。
bundle-check-json-syntax = JSON 語法錯誤：%detail%。
bundle-check-json-eof = JSON 尚未完整，文字就已結束
bundle-check-json-unexpected = 非預期的字元 %char%
bundle-check-json-expected = 此處應為 %expected%
bundle-check-not-object = JSON 必須是單一資源物件。
bundle-check-not-bundle = resourceType 為「%found%」；batch 或 transaction 必須是 Bundle。
bundle-check-missing-type = 缺少 Bundle.type：請設為 batch 或 transaction。
bundle-check-bad-type = Bundle.type 為「%found%」。只有 batch 與 transaction 類型的 Bundle 可以送出，因為只有它們的每個項目都帶有請求（method 與 url）。
bundle-check-entry-not-array = Bundle.entry 必須是陣列。
bundle-check-no-entries = 這個 Bundle 沒有任何項目，送出後不會執行任何動作。
bundle-check-entry-not-object = 項目 %entry% 不是 JSON 物件。
bundle-check-no-request = 項目 %entry% 沒有 request：batch 或 transaction 的每個項目都需要 request.method 與 request.url。
bundle-check-no-method = 項目 %entry%：缺少 request.method。
bundle-check-bad-method = 項目 %entry%：request.method「%method%」不是 GET、POST、PUT、PATCH、DELETE、HEAD 其中之一。
bundle-check-no-url = 項目 %entry%：缺少 request.url。
bundle-check-bad-url = 項目 %entry%：%method% 的 request.url 應為 Type/id 格式（條件式 %method% 則為 Type?search），而不是「%url%」。
bundle-check-no-resource = 項目 %entry%：%method% 項目必須包含 resource。
bundle-check-no-resource-type = 項目 %entry%：resource 沒有 resourceType。
bundle-check-url-type-mismatch = 項目 %entry%：request.url 指向 %url_type%，但資源是 %type%。
bundle-check-id-mismatch = 項目 %entry%：request.url 的 id 為「%url_id%」，但 resource.id 為「%id%」。
bundle-check-duplicate-full-url = 項目 %entry%：fullUrl %fullurl% 也被項目 %other% 使用。
bundle-check-unresolved-urn = 項目 %entry%：參照 %ref% 在此交易中找不到對應 fullUrl 的項目。
bundle-check-too-large = 此 Bundle 大小為 %size%，超過伺服器可接受的上限（%limit%）。請拆分，或在伺服器上調高 HFS_MAX_BODY_SIZE。

## 驗證但不匯入 ($validate)：批次頁與驗證頁
nav-validate = 驗證
validate-run = 驗證
validate-run-hint = 在伺服器上檢查此 Bundle（$validate），不會匯入任何資料。
validate-per-entry = 逐一驗證每個項目
validate-per-entry-hint = 另外對每個項目的資源執行 $validate，並依其 meta.profile 驗證。
validate-running = 驗證中…
validate-progress = 正在驗證第 %done% 個項目，共 %total% 個…
validate-result-heading = 驗證結果
validate-heading-bundle = Bundle
validate-heading-resource = 資源
validate-heading-entries = 逐一驗證的項目
validate-verdict-ok = 有效：沒有錯誤或警告
validate-verdict-errors = 錯誤：%errors% · 警告：%warnings%
validate-verdict-warnings = 有效，但有警告：%warnings%
validate-group-error = 錯誤
validate-group-warning = 警告
validate-group-information = 資訊
validate-sev-fatal = 嚴重
validate-sev-error = 錯誤
validate-sev-warning = 警告
validate-sev-information = 資訊
validate-col-severity = 嚴重度
validate-col-location = 位置
validate-col-code = 代碼
validate-col-message = 訊息
validate-entry-label = 項目 %n%（%name%）
validate-entry-label-bare = 項目 %n%
validate-request-failed = 驗證請求失敗（%detail%）。
validate-page-heading = 驗證
validate-page-lede = 依 FHIR 規則與此伺服器已知的 profile 檢查任何資源或 Bundle，不會儲存任何資料。
validate-input = 資源
validate-input-label = 資源或 Bundle JSON
validate-input-placeholder = 貼上 FHIR 資源或 Bundle…
validate-profile = Profile（選填）
validate-profile-placeholder = 例如 https://twcore.mohw.gov.tw/ig/twcore/StructureDefinition/Patient-twcore
validate-profile-hint = StructureDefinition 的 canonical URL；清單列出此伺服器上儲存的 profile。資源本身的 meta.profile 一律會一併檢查。
validate-profiles-loaded = 共有 %count% 個 profile 可選

## FHIR package (IG) management (/ui/packages)
nav-packages = IG 套件
packages-title = IG 套件
packages-lede = 安裝、升級與移除 FHIR 實作指引（npm 套件）。Profile 與其他 conformance 資源寫入本伺服器，術語則送往術語伺服器。
packages-disabled = 套件管理功能未開啟。請在伺服器設定 HFS_ADMIN_UI=true，才能在此安裝與移除套件。
packages-back = 回到 IG 套件
packages-tabs-label = 套件檢視
packages-tab-installed = 已安裝
packages-tab-market = 市集
packages-tab-upload = 上傳 .tgz
packages-status-registry = 套件來源
packages-status-terminology = 術語伺服器
packages-status-cache = 套件快取
packages-registry-public = packages.fhir.org（備援：packages2.fhir.org）
packages-registry-mirror = 鏡像站：%urls%
packages-registry-off = 已關閉 — 僅能使用上傳與已快取的套件
packages-terminology-none = 未設定 — 術語會存入本伺服器
packages-installed-search = 搜尋已安裝的套件…
packages-col-name = 套件
packages-col-version = 版本
packages-col-fhir = FHIR
packages-col-installed = 安裝時間
packages-col-resources = 資源數
packages-col-dependencies = 相依
packages-col-status = 狀態
packages-installed-count = 已安裝 %count% 個套件
packages-state-installed = 已安裝
packages-state-installing = 安裝中
packages-state-failed = 失敗
packages-state-cancelled = 已中止
packages-explicit = 指定安裝
packages-dependency-of = 相依套件
packages-jobs-empty = 伺服器啟動後尚無套件工作。
packages-job-plan = 預覽（未安裝）
packages-job-install = 安裝
packages-job-uninstall = 移除
packages-job-queued = 排隊中
packages-job-running = 執行中
packages-job-succeeded = 完成
packages-job-completed-with-errors = 完成但有錯誤
packages-job-failed = 失敗
packages-job-cancelled = 已中止
packages-market-search = 以名稱、標題或發布單位搜尋實作指引…
packages-filter-category = 分類
packages-filter-country = 國家
packages-filter-authority = 發布單位
packages-filter-fhir = FHIR 版本
packages-market-count = 共 %count% 份實作指引
packages-market-unavailable = 無法取得市集索引：%detail%
packages-market-empty = 沒有符合條件的實作指引。
packages-installed-versions = 已安裝：%versions%
packages-install = 安裝…
packages-install-name = 套件名稱
packages-install-name-placeholder = 例如 hl7.fhir.us.core
packages-install-version = 版本
packages-install-version-latest = 最新版
packages-install-version-hint = 版本清單來自套件來源；來源關閉時則來自套件快取。
packages-upload-drop = 將 FHIR 套件（.tgz）拖放到這裡
packages-upload-browse = 或點選以選擇檔案
packages-upload-hint = 不需連網：會檢查壓縮檔（路徑、大小、package.json）後存入伺服器的套件快取。套件來源關閉時，相依套件也需一併上傳，或在安裝計畫中略過。
packages-upload-reading = 正在上傳 %name%…
packages-upload-failed = 上傳失敗：%detail%
packages-wizard-heading = 安裝 %package%
packages-wizard-steps = 安裝步驟
packages-step-options = 選項
packages-step-progress = 進度
packages-step-result = 結果
packages-wizard-planning = 正在解析相依關係並讀取套件…
packages-tree-lede = 此套件與其所需的全部套件。FHIR 核心定義已內建於本伺服器，不會匯入。
packages-action-install = 安裝
packages-action-reinstall = 重新安裝
packages-action-upgrade = 從 %from% 升級
packages-action-satisfied = 已安裝（%by%）
packages-action-embedded = 伺服器內建
packages-action-skipped = 略過
packages-action-missing = 找不到
packages-skip-dependency = 略過
packages-counts-hfs = %count% 筆資源寫入本伺服器
packages-counts-hts = %count% 筆送往術語伺服器
packages-counts-examples = 略過 %count% 筆範例
packages-conflict-adopts = %count% 筆已存在且內容相同（納入管理）
packages-conflict-overwrites-unmanaged = %count% 筆會覆寫不屬於任何套件的資源（移除時保留）
packages-conflict-shared = %count% 筆與其他套件共用
packages-conflict-replaces-version = %count% 筆取代已安裝的版本
packages-conflict-renamed = %count% 筆的 id 會加上版本後綴
packages-conflict-renamed-clash = %count% 筆與其他資源 id 相同，將改用新 id
packages-plan-totals = %packages% 個套件 · %hfs% 筆資源寫入本伺服器 · %hts% 筆送往術語伺服器
packages-plan-warning = 注意：%detail%
packages-plan-failed = 無法產生安裝計畫：%detail%
packages-plan-package-error = %package%：%detail%
packages-opt-examples = 一併匯入範例資源
packages-opt-examples-hint = 範例（package/example/，或 IG 標示為範例者）預設不匯入。
packages-opt-dependencies = 安裝相依套件
packages-opt-mode = 已安裝其他版本時
packages-opt-mode-upgrade = 升級：以新版本取代
packages-opt-mode-side = 並存：兩者都保留（id 衝突時加上版本後綴）
packages-opt-policy = 相依套件版本
packages-opt-policy-newer = 已安裝的較新版本即可滿足相依（建議）
packages-opt-policy-exact = 完全依各套件指定的版本安裝
packages-opt-terminology = 術語（CodeSystem、ValueSet、ConceptMap）
packages-opt-terminology-auto = 術語伺服器（未設定時存入本伺服器）
packages-opt-terminology-hfs = 僅存入本伺服器
packages-opt-terminology-both = 兩者皆存
packages-next = 下一步
packages-back-step = 上一步
packages-cancel = 取消
packages-stop = 取消安裝
packages-close = 關閉
packages-progress-packages = 第 %done% 個套件，共 %total% 個
packages-progress-resources = %done% / %total% 筆資源
packages-col-type = 資源類型
packages-col-written = 已寫入
packages-col-failed = 失敗
packages-col-skipped = 略過
packages-log = 紀錄
packages-result-ok = 已安裝 %count% 個套件，沒有錯誤。
packages-result-ok-skipped = 已安裝 %count% 個套件，沒有錯誤；跳過 %skipped% 項（說明如下）。
packages-result-retry = 重試 %job%：重新嘗試了 %count% 個套件。
packages-plan-blocked = 這個套件無法安裝到此端點。
packages-result-errors = 已完成：安裝 %count% 個套件，%errors% 個錯誤。
packages-result-failed = 安裝失敗：%detail%
packages-result-cancelled = 已中止。已寫入的資源仍登記在此套件名下，移除該套件即可清除。
packages-errors-heading = 問題與跳過的項目
packages-col-package = 套件
packages-col-resource = 資源
packages-col-message = 訊息
packages-download-report = 下載報告（JSON）
packages-view-installed = 檢視已安裝的套件
packages-reindex-label = 重建索引
packages-reindex-progress = %done% / %total%
packages-reindex-done = 已重建索引：%count% 筆資源（耗時 %duration%）
packages-reindex-done-errors = 有 %errors% 筆資源無法建立索引，詳情請見伺服器記錄。
packages-reindex-cancelled = 重建索引已在處理 %done% / %total% 筆資源後取消。
packages-reindex-running-elsewhere = 此端點已有重建索引正在執行，頁首顯示其進度。
packages-reindex-head = 重建索引（%count% 種類型）
packages-reindex-head-one = 重建索引（1 種類型）
packages-reindex-why = 為什麼需要重建索引
packages-reindex-running = 重建索引中
packages-reindex-pop-title = %count% 筆資源需要重建搜尋索引
packages-reindex-pop-text = 這些資源在 SearchParameter 變更前就已儲存，重建索引前，以變更後的參數搜尋找不到它們。
packages-reindex-pop-count = %count% 筆資源
packages-reindex-reason-added = %who%：新增 %count% 個 SearchParameter（%codes%）
packages-reindex-reason-changed = %who%：變更 %count% 個 SearchParameter（%codes%）
packages-reindex-reason-removed = %who%：移除 %count% 個 SearchParameter（%codes%）
packages-reindex-reason-direct = 直接寫入
packages-reindex-reason-upgrade = 伺服器升級：搜尋索引方式已變更（%codes%）
packages-reindex-sp-notice = 此安裝新增了 %count% 個 SearchParameter，既有資料需重建索引後才能以這些參數搜尋 — 使用頁首的「重建索引」
packages-reindex-sp-notice-go = 前往「重建索引」
packages-reindex-detail-notice = 此套件的 %count% 個 SearchParameter 尚未套用到既有資料，此端點的搜尋索引需要重建。
packages-reindex-detail-go = 前往 IG 套件重建索引
packages-job-reindex = 重建索引
packages-job-interrupted = 已中斷
packages-reindex-scope-all = 整個端點
packages-reindex-scope-more = %types% …(+%more%)
packages-reindex-started-by = 由 %who% 啟動
packages-reindex-by-server = 由伺服器自動啟動
packages-reindex-view-job = 檢視工作
packages-reindex-cancel = 取消
packages-reindex-cancel-requested = 正在取消重建索引：會在目前這一批處理完後停止。
packages-reindex-cancel-failed = 無法取消重建：%detail%
packages-reindex-job-title = 重建搜尋索引
packages-reindex-not-found = 找不到這個重建索引工作。
packages-reindex-fact-scope = 範圍
packages-reindex-fact-mode = 啟動方式
packages-reindex-fact-started-by = 啟動者
packages-reindex-fact-created = 建立時間
packages-reindex-fact-finished = 結束時間
packages-reindex-fact-duration = 耗時
packages-reindex-fact-resources = 資源
packages-reindex-fact-entries = 索引項目
packages-reindex-fact-errors = 錯誤
packages-reindex-fact-cancelled-by = 取消者
packages-reindex-fact-id = 工作 ID
packages-reindex-mode-whole = 整個端點
packages-reindex-mode-pending = 待重建的類型（重建索引）
packages-reindex-mode-types = 指定類型
packages-reindex-mode-resources = 指定資源（重試）
packages-reindex-mode-range = ID 範圍
packages-reindex-mode-since = 某時間後更新的資源
packages-reindex-mode-clear = 僅清除索引
packages-reindex-mode-metadata = 僅搜尋中繼資料
packages-reindex-mode-automatic = 自動（大量匯入後）
packages-reindex-types-title = 各資源類型
packages-reindex-col-type = 類型
packages-reindex-col-status = 狀態
packages-reindex-col-resources = 資源
packages-reindex-col-entries = 索引項目
packages-reindex-col-errors = 錯誤
packages-reindex-col-duration = 耗時
packages-reindex-type-pending = 尚未處理
packages-reindex-type-running = 執行中
packages-reindex-type-completed = 完成
packages-reindex-type-failed = 失敗
packages-reindex-type-cancelled = 已取消
packages-reindex-cleared-title = 待重建狀態
packages-reindex-cleared-all = 端點的所有資源類型都已標記為最新。
packages-reindex-cleared-types = 已不再待重建：%types%
packages-reindex-cleared-none = 沒有任何類型被標記為最新：它涵蓋的類型仍待重建。
packages-reindex-cleared-partial = 這個工作只重建了類型中的部分資源，不會改變待重建狀態。
packages-reindex-cleared-running = 重建結束時才會將類型標記為最新。
packages-reindex-errors-omitted = 另有 %count% 筆錯誤只計數、未列出。
packages-request-failed = 請求失敗：%detail%
packages-sign-in = 請以管理者帳號登入以管理套件。
packages-detail-loading = 載入中…
packages-detail-not-installed = 尚未安裝 %package%。
packages-meta-canonical = Canonical
packages-meta-fhir = FHIR 版本
packages-meta-source = 來源
packages-meta-sha1 = SHA-1
packages-meta-verified = 已與套件來源核對
packages-meta-installed-at = 安裝時間
packages-meta-requested-by = 安裝者
packages-meta-status = 狀態
packages-detail-dependencies = 相依套件
packages-detail-no-dependencies = 沒有相依套件。
packages-detail-dependents = 被以下套件需要
packages-detail-no-dependents = 沒有已安裝的套件需要此套件。
packages-dep-embedded = 內建
packages-dep-skipped = 略過
packages-dep-missing = 未安裝
packages-detail-resources = 資源
packages-detail-resources-count = %count% 筆資源
packages-target-hfs = 本伺服器
packages-target-hts = 術語伺服器
packages-res-shared = 亦屬於 %packages%
packages-res-preexisting = 安裝前即已存在（移除時保留）
packages-col-id = Id
packages-col-url = Canonical
packages-col-where = 存放位置
packages-col-note = 備註
packages-upgrade = 升級…
packages-upgrade-to = 升級至 %version%
packages-remove = 移除…
packages-remove-title = 移除 %package%
packages-remove-lede = 只會刪除僅由此套件帶入的資源、註銷其 profile，並從術語伺服器刪除其術語。與其他套件共用或安裝前即已存在的資源會保留。
packages-remove-blocked = %packages% 仍相依於此套件，無法移除。
packages-remove-confirm = 請輸入 %name% 以確認
packages-remove-submit = 移除套件
packages-removing = 移除中…
packages-removed = 已移除：刪除 %deleted% 筆資源，保留 %kept% 筆。


## Terminology management (HTS_ADMIN_UI): inventory, delete, jobs, archive import

## Administrator sign-in (HFS_ADMIN_PASSWORD / HTS_ADMIN_PASSWORD), shared by
## both consoles: /ui/admin/login and /ui/hts/login.
admin-login-title = 管理員登入
admin-login-lede = 安裝套件、管理租戶、匯入術語等管理頁面需要管理員密碼。
admin-login-user = 使用者名稱
admin-login-password = 密碼
admin-login-submit = 登入
admin-login-invalid = 使用者名稱或密碼錯誤。
admin-login-throttled = 您的位址登入失敗次數過多，請於 { $minutes } 分鐘後再試。
admin-login-cross-site = 登入表單必須從本站送出。請重新整理頁面後再試一次。
admin-login-locked = 管理功能已鎖定：此伺服器未設定管理員密碼。請設定 { $var }（或 { $var }_FILE）後重新啟動。
admin-user-hint = 管理員

## Navigation between and within the consoles (UI/UX review §4.2): the
## topbar product switcher both consoles share, and the breadcrumb trail.
product-switch-label = 切換主控台
product-switch-fhir = FHIR 伺服器
product-switch-terminology = 術語服務
product-switch-new-tab = 在新分頁開啟
breadcrumb-label = 導覽路徑
editor-new-title = 新增 { $type }
editor-crumb-new = 新增
history-heading-for = 歷程 · { $subject }
history-crumb = 歷程
tenants-default-tag = 預設
tenants-default-hint = 伺服器的預設租戶：未指定租戶的請求都會進入此租戶，因此無法刪除。
tenants-error-delete-default = 「{ $id }」是伺服器的預設租戶，無法在此取消登錄。
tenants-delete-title = 確定要取消登錄租戶「{ $id }」嗎？
tenants-delete-impact = 租戶「{ $id }」目前有 { $count } 筆資源。取消登錄只會將它從租戶登錄表中移除；除非透過 API 清除，否則已儲存的資料會保留。
tenants-delete-type-id = 請輸入 { $id } 以確認
tenants-delete-submit = 取消登錄

## ---- Keys added by upstream v0.2.8 (merged into the fork 2026-11) ----
action-back = 返回
tenants-stat-total-sub-partial = { $count ->
    [one] 已登錄 { $count } 個 · 尚未完成探索
   *[other] 已登錄 { $count } 個 · 尚未完成探索
}
tenants-stat-resources-sub-stale = 所有租戶合計 · 可能不是最新
tenants-stat-pending = 計算中…
tenants-stat-unavailable = 目前無法取得
tenants-stat-unsupported = 此儲存後端不提供
tenants-counts-pending = 正在計算各租戶的資源數…
tenants-counts-refreshing = 正在更新資源數；目前顯示 { $time } 的數字。
tenants-counts-ready = 資源數計算於 { $time }。
tenants-counts-partial = 資源數計算於 { $time }，但並非每個租戶都能檢查。
tenants-counts-stale = { $time } 的數字可能不是最新：最近一次計算失敗。
tenants-counts-unavailable = 目前無法取得資源數。
tenants-counts-unsupported = 此儲存後端無法依租戶計算資源數。
tenants-counts-presence = 此儲存後端只回報哪些租戶有資料，不回報資源數量。
tenants-counts-approx-pointers = 數字為近似值：以儲存指標計算，包含已刪除的資源。
tenants-counts-approx-index = 數字來自搜尋索引，可能落後於最近的寫入。
tenants-counts-refresh = 重新整理
tenants-count-pending = 計算中…
tenants-count-unknown = 未知
tenants-count-unsupported = 此儲存後端不計算
tenants-count-unavailable = 無法取得數量
tenants-count-present = 有資料
tenants-count-present-note = 有資料；此儲存後端不計算數量
tenants-count-stale = 可能不是最新
tenants-count-approx = 近似值，並非有效資源的精確數量
chart-approximate-history-note = 近似值：依最近的寫入計算，仍在與儲存資料核對。虛線只顯示自從計數器從儲存讀取後所記錄的寫入；較早的歷史仍在載入中。
chart-legend-history-loading = 歷史載入中
history-op-create = 建立
history-op-update = 更新
history-op-patch = 修補
history-op-delete = 刪除
history-op-version = 版本
history-feed-resource = 資源
history-feed-version = 版本
history-feed-interaction = 操作
history-feed-when = 時間
history-feed-more = 載入更多
history-feed-empty = 尚無歷史紀錄。
history-feed-loading = 正在載入歷史紀錄…
history-feed-error = 無法載入歷史紀錄。
sp-degraded-unsupported = 此儲存後端無法列出搜尋參數——對 /SearchParameter 的自我呼叫回應 501 Not Implemented，因為後端不支援此類型的搜尋。
sp-empty = 此伺服器沒有儲存此 FHIR 版本的搜尋參數，因此沒有可列出的項目。
cmp-degraded-unsupported = 此儲存後端無法列出 compartment 定義——對 /CompartmentDefinition 的自我呼叫回應 501 Not Implemented，因為後端不支援此類型的搜尋。
cmp-empty = 此伺服器沒有儲存此 FHIR 版本的 compartment 定義，因此沒有可列出的項目。
plain-read = 開啟 {"{type}"} {"{id}"}
editor-save-target = 將儲存為 { $target }
editor-id-exists = { $target } 已存在。儲存會為它新增一個版本。
editor-id-exists-confirm = 儲存新版本
unsaved-leave-confirm = 有尚未儲存的變更。要捨棄並離開此頁嗎？
unsaved-leave-action = 捨棄並離開
confirm-dialog-ok = 確認
editor-format = 格式化
editor-format-title = 格式化文件（Shift+Alt+F）
editor-format-invalid = 請先修正 JSON 語法錯誤再格式化。
editor-collection-add = 新增
editor-add-undo-pending = 表單更新中，暫時無法復原。
editor-add-undo-unavailable = 文件已變更，無法再復原。
editor-update-failed = 表單更新失敗。請重試變更的欄位，再新增或移除元素。
bulk-import-result-warnings = 警告
bulk-import-result-warnings-note = { $count ->
    [one] { $count } 筆資源有警告（例如正在重建搜尋索引）
   *[other] { $count } 筆資源有警告（例如正在重建搜尋索引）
}
ui-combobox-name-now = 目前為 { $name }
ui-combobox-footer-total = { $count } 筆符合 · 捲動以載入更多
ui-combobox-footer-more = 還有更多符合項目 · 捲動以載入更多
ui-combobox-footer-end = 已到結果結尾
ui-combobox-loading-more = 正在載入更多符合項目…
bulk-export-run-again = 再次執行
bulk-export-view-files = 檢視檔案
bulk-export-more-actions = 更多動作
bulk-export-detail-job-heading = 工作
bulk-export-detail-field-scope = 範圍
bulk-export-detail-field-started = 開始時間
bulk-export-detail-field-duration = 耗時
bulk-export-detail-outputs-heading = 輸出檔案
bulk-export-detail-col-type = 資源類型
bulk-export-detail-col-files = 檔案
bulk-export-detail-outputs-empty = 此匯出沒有產生輸出檔案。
vd-results-running = 查詢執行中…
vd-quickfix-menu = 快速修正
sql-rail-no-match = 沒有符合「{ $filter }」的項目。
sql-rail-clear-filter = 清除篩選
sql-rail-selection-filtered = 不在依「{ $filter }」篩選後的清單中。
lib-tables-kind-value-set = ValueSet
lib-tables-kind-concept-map = ConceptMap
batch-connection-dropped = 伺服器回應前連線已關閉。如果您的登入工作階段已過期，請重新登入；此 bundle 也可能超過伺服器接受的大小。
sql-library-select-title = 選擇一個查詢或檢視
sql-library-select-lede = 從清單中選擇一個項目，或建立新的項目。
sql-library-unavailable-title = 無法使用此選取項目
sql-library-unavailable-lede = 無法確認可用的查詢與檢視。


# Console redesign: sidebar blocks and route tabs (REDESIGN.md §5)
nav-route-tabs = 本區頁面
rail-show-empty = 顯示無資料類型
activity-jobs = 工作
activity-idle = 沒有進行中的工作
activity-running = { $count } 個工作進行中
activity-detail = 術語匯入進行中：{ $imports } · 同步：{ $syncs } · 驗證掃描：{ $scans }

## 複製端點的佈建進度（src/manager/provisioning.rs）
activity-detail-provisioning = 佈建中的端點：{ $count }
activity-provisioning-one = 正在佈建 { $endpoint } · { $percent }%
activity-detail-packages = IG 套件工作：{ $count }
activity-detail-reindex = 重建索引：{ $count }
activity-reindex-one = 正在重建索引 · { $endpoint }
activity-package-one = 套件工作進行中 · { $endpoint }
prov-title = 佈建
prov-queued = 等待工作程序
prov-running = 複製中
prov-complete = 已就緒
prov-failed = 佈建失敗
prov-cancelled = 佈建已取消
prov-resuming = 已續行（第 { $attempt } 次）·
prov-phase-preparing = 準備中
prov-phase-settings = 正在複製設定
prov-phase-resources = 正在複製資源
prov-phase-history = 正在複製歷史版本
prov-phase-search-index = 正在複製搜尋索引
prov-phase-full-text = 正在複製全文索引
prov-phase-packages = 正在複製套件
prov-phase-finalizing = 正在提交複製內容
prov-phase-validation = 正在註冊 Profile
prov-phase-catch-up = 正在同步新變更
prov-phase-enabling = 正在啟用
prov-state-pending = 等待中
prov-state-running = 進行中
prov-state-done = 完成
prov-state-skipped = 略過
prov-state-failed = 失敗
prov-unit-resources = 筆資源
prov-unit-rows = 列
prov-eta-sec = 約剩 { $n } 秒
prov-eta-min = 約剩 { $n } 分鐘
prov-eta-unknown = 正在估算剩餘時間…
prov-started = 開始於 { $at }
prov-retry = 重試
prov-target-holds-data = 租戶 { $tenant } 仍有殘留資料（可能來自已刪除的端點），因此沒有複製任何資料。請清除殘留資料後重試。
prov-purge-retry = 清除殘留資料並重試
prov-purge-retry-confirm = 要永久刪除租戶 { $tenant } 中的所有資料並重新複製嗎？此動作無法復原。
prov-delete = 刪除端點
prov-cancel = 取消複製
prov-cancel-confirm = 要取消複製嗎？已複製的內容不會保留；端點會維持佈建中，直到您重試或刪除它。
prov-phases = 佈建階段
prov-types = { $count } 種資源類型

## List-and-editor workspace (hm/vd-layout): rail toggle, quick switcher, editor/form split.
ws-rail-collapse = 收合清單
ws-rail-expand = 顯示清單
ws-switch-vd = 切換 ViewDefinition
ws-switch-lib = 切換到其他項目
ws-switch-filter = 依名稱篩選
ws-switch-none = 沒有符合的項目
ws-switch-more = 開啟完整清單
ws-pane-label = 編輯器版面
ws-pane-json = JSON
ws-pane-both = 並排
ws-pane-form = 表單
ws-split-label = 調整編輯器與表單的寬度
sb-collapse = 收合側邊欄
sb-expand = 展開側邊欄
sb-collapsed = 側邊欄已收合
sb-expanded = 側邊欄已展開

## Validation scan (crates/ui/src/validation_scan.rs)
nav-validation-scan = 驗證掃描
vscan-title = 驗證掃描
vscan-lede = 在開啟強制模式之前，以強制模式相同的規則驗證此端點已儲存的每一筆資源。
vscan-validate-one = 驗證單一資源
vscan-endpoint-settings = 驗證設定
vscan-unavailable-title = 無法使用驗證掃描
vscan-unavailable = 驗證掃描需要端點管理功能（HFS_MANAGER=on）。
vscan-start-title = 開始掃描
vscan-types = 資源類型
vscan-types-hint = 全部不勾選即掃描所有類型。
vscan-types-text-hint = 以逗號分隔資源類型；留空即掃描所有類型。
vscan-types-total = 共 { $total } 筆現有資源。
vscan-advanced = 速度限制
vscan-defaults = 伺服器預設：
vscan-concurrency = 同時驗證的資源數
vscan-rate = 每秒資源數
vscan-rate-hint = 0 代表不限制。端點負載高時請設低一點。
vscan-one-active = 此端點已有進行中的掃描，請先繼續或取消它。
vscan-needs-admin = 開始、暫停或取消掃描需要此端點的管理員角色。
vscan-start = 開始掃描
vscan-settings-title = 驗證器設定
vscan-settings-lede = 掃描套用的規則，與強制模式下寫入此端點時相同。
vscan-setting-scan-as = 驗證方式
vscan-setting-scan-as-value = 強制（有錯誤即視為無效）
vscan-setting-mode = 目前模式
vscan-setting-inherited = { $value }（伺服器設定）
vscan-setting-terminology = 術語檢查
vscan-setting-terminology-server = 術語伺服器
vscan-setting-stored-profiles = 已儲存的設定檔
vscan-setting-required-profiles = 必要設定檔
vscan-setting-meta-profiles = meta.profile 宣告
vscan-setting-fhir-version = FHIR 版本
vscan-yes = 是
vscan-no = 否
vscan-none = 無
vscan-unlimited = 不限制
vscan-limits = 同時 { $concurrency } 筆 · 每秒 { $rate } 筆 · 每頁 { $page } 筆
vscan-limits-label = 限制
vscan-started-by = 啟動者
vscan-none-yet-title = 尚未掃描
vscan-none-yet = 開始掃描，看看強制模式會拒絕更新多少筆已儲存的資源。
vscan-state-queued = 排隊中
vscan-state-running = 執行中
vscan-state-paused = 已暫停
vscan-state-completed = 已完成
vscan-state-failed = 失敗
vscan-state-cancelled = 已取消
vscan-progress = { $planned } 筆中已掃描 { $scanned } 筆
vscan-progress-planning = 正在計算資源數…
vscan-verdict-safe = 可以開啟強制模式：{ $total } 筆中 0 筆無效。
vscan-verdict-unsafe = 尚不宜開啟強制模式：{ $total } 筆中 { $invalid } 筆無效。
vscan-verdict-partial = 目前：已掃描 { $total } 筆，{ $invalid } 筆無效。
vscan-pause = 暫停
vscan-resume = 繼續
vscan-cancel = 取消掃描
vscan-cancel-confirm = 要取消這次掃描嗎？已有的統計會保留。
vscan-pausing = 目前這一頁完成後暫停…
vscan-cancelling = 目前這一頁完成後取消…
vscan-run-settings = 這次掃描的設定
vscan-by-type = 依資源類型
vscan-by-issue = 依問題
vscan-col-type = 類型
vscan-col-scanned = 已掃描
vscan-col-invalid = 無效
vscan-col-warnings = 僅警告
vscan-col-severity = 嚴重度
vscan-col-code = 代碼
vscan-col-path = 路徑
vscan-col-resources = 資源數
vscan-col-example = 範例
vscan-col-started = 開始時間
vscan-col-state = 狀態
vscan-col-result = 結果
vscan-occurrences = 出現 { $count } 次
vscan-no-issues = 沒有問題。
vscan-issues-more = 另有 { $count } 項未顯示。
vscan-failures-dropped = 清單保留 { $kept } 筆無效資源；另有 { $dropped } 筆已計入統計但未列出。
vscan-failures = 無效資源
vscan-failures-total = 共 { $total } 筆無效資源 · 第 { $page } / { $pages } 頁
vscan-filter-any = 全部
vscan-filter-apply = 篩選
vscan-filter-clear = 清除篩選
vscan-errors = { $count } 個錯誤
vscan-warnings = { $count } 個警告
vscan-no-failures = 沒有無效資源。
vscan-pages = 無效資源分頁
vscan-prev = 上一頁
vscan-next = 下一頁
vscan-history = 此端點的掃描紀錄
vscan-history-verdict = { $total } 筆中 { $invalid } 筆無效
vscan-hint-last = 最近一次驗證掃描（{ $date }）：{ $total } 筆中 { $invalid } 筆無效。
vscan-hint-none = 尚未做過驗證掃描：開啟強制模式後，未通過驗證的已儲存資源在更新時會被拒絕。
vscan-hint-run = 開啟強制模式前，先檢查已儲存的資料。
vscan-hint-open = 開啟驗證掃描
vscan-exclude-legend = 略過項目
vscan-exclude-packages = 略過 IG 套件資源與內建定義
vscan-exclude-packages-hint = 已安裝套件寫入的定義類資源與範例，以及伺服器依 FHIR 規格內建的搜尋參數與 Compartment 定義，都不是此端點的資料，其本身的瑕疵會淹沒判定結果。
vscan-exclude-audit = 略過 AuditEvent
vscan-exclude-audit-hint = 稽核事件由伺服器寫入且永不修改，enforce 不會影響它們。若在上方勾選 AuditEvent，仍會掃描。
vscan-exclude-packages-short = 略過套件與內建資源
vscan-exclude-audit-short = 略過 AuditEvent
vscan-col-skipped = 已略過（套件／內建）
vscan-skipped-packages = 已略過 { $count } 筆套件或內建資源
vscan-skipped-audit = 已略過 { $count } 筆 AuditEvent
vscan-settings-label = 驗證器：
vscan-tabs-label = 掃描結果
vscan-history-tab = 掃描歷史
vscan-group-errors = 錯誤
vscan-group-warnings = 警告
vscan-group-info = 資訊
vscan-group-kinds = { $count } 種問題
vscan-show-more = 顯示全部
vscan-kpi-of = 共規劃 { $planned } 筆
vscan-kpi-invalid-sub = 強制模式下更新會被拒絕
vscan-kpi-warnings-sub = 有效，但有警告
vscan-kpi-skipped = 已略過
vscan-kpi-skipped-sub = 套件與內建資源、AuditEvent
vscan-types-show-all = 顯示全部 { $count } 種類型
vscan-types-only-findings = 只顯示有問題的類型
vscan-types-all-clean = 所有已掃描的類型都沒有問題。
vscan-types-hidden = 已隱藏 { $count } 種沒有問題的類型。

## Shared typed FHIR inputs (assets/fhir-inputs.js)
fhir-input-invalid-integer = 請輸入整數。
fhir-input-invalid-decimal = 請輸入數字，例如 1.50。
fhir-input-invalid-date = 請使用 YYYY、YYYY-MM 或 YYYY-MM-DD。
fhir-input-invalid-datetime = 請使用 YYYY、YYYY-MM、YYYY-MM-DD 或含時區的 YYYY-MM-DDThh:mm:ss。
fhir-input-invalid-instant = 請使用含時區的 YYYY-MM-DDThh:mm:ss.sss。
fhir-input-invalid-time = 請使用 hh:mm:ss。
fhir-input-invalid-uri = URI 不能包含空白。
fhir-input-invalid-url = 請輸入絕對 URL，例如 https://example.org/x。
fhir-input-invalid-canonical = 請輸入 canonical URL，可加上 |版本。
fhir-input-invalid-reference = 請使用 類型/id、絕對 URL 或 #contained-id。
fhir-input-blank = 請輸入值，或移除此欄位。
fhir-input-too-long = 最多 { $max } 個字元。
fhir-input-below-min = 不可小於 { $min }。
fhir-input-above-max = 不可大於 { $max }。
fhir-input-below-min-exclusive = 必須大於 { $min }。
fhir-input-above-max-exclusive = 必須小於 { $max }。
fhir-input-not-in-list = 請從清單中選擇。
fhir-input-no-matches = 沒有符合的項目。
fhir-input-type-to-search = 輸入文字以搜尋…
fhir-input-searching = 搜尋中…
fhir-input-unavailable = 無法取得值集——請直接輸入代碼。
fhir-input-too-many = 顯示 { $total } 筆中的 { $shown } 筆——請輸入文字縮小範圍。
fhir-input-max-items = 最多選擇 { $max } 項。
fhir-input-use-typed = 使用「{ $text }」
fhir-input-remove-chip = 移除 { $label }

## Resource editor typed controls (hm/editor-smart-inputs)
editor-switch-unset = 未設定
editor-date-pick = 選擇日期
editor-date-day = 日期
editor-date-precision = 精確度
editor-date-precision-day = 日（YYYY-MM-DD）
editor-date-precision-month = 月（YYYY-MM）
editor-date-precision-year = 年（YYYY）
editor-date-time = 時間
editor-date-datetime = 日期與時間
editor-date-zone = 時區
editor-date-apply = 套用
editor-choose-code = 請選擇…
editor-code-not-listed = 不在值集中
editor-search-or-type = 搜尋或輸入…
editor-quantity-value = 數值
editor-quantity-unit = 單位
editor-multi-add = 新增代碼…
editor-max-chars = ≤ { $max } 個字元
editor-profile = Profile
editor-show-all = 顯示所有元素
editor-server-checking = 正在由伺服器檢查…
editor-server-ok = 伺服器檢查通過
editor-server-issues = 伺服器：{ $count } 個問題
editor-server-title = 伺服器驗證（儲存時會檢查的項目）
editor-server-unavailable = 無法進行伺服器檢查
editor-confirm-switch-type = 要切換成其他型別嗎？目前的值會被移除。
editor-show-fields = 顯示欄位
editor-hide-fields = 隱藏欄位
editor-invalid-fields = 請先修正標示的欄位再儲存。
editor-required-hint = 必填（至少 1）
editor-help = 欄位說明
editor-help-cardinality = 基數
editor-help-required = 必填
editor-help-binding = 綁定
editor-help-range = 範圍
editor-help-max-length = 最大長度
editor-help-targets = 可參照類型
editor-help-path = 路徑
editor-switch-type = 切換型別
editor-move-up = 上移
editor-move-down = 下移
editor-check-period = 開始時間晚於結束時間。
editor-check-range = 下限大於上限。

## Search builder: typed value controls (search_value.rs)
sv-choose-codes = 選擇代碼…
sv-or-hint = 選多個代碼時，符合任一個即可（OR）。
sv-system = 代碼系統
sv-code = 代碼
sv-code-placeholder = 搜尋代碼，或輸入 system|code
sv-date = 日期
sv-range = 日期區間（起 – 迄）
sv-from = 起
sv-to = 迄
sv-number = 數值
sv-unit = 單位（UCUM）
sv-reference = 資源
sv-reference-placeholder = 搜尋，或輸入 Type/id
sv-chain = 或依被參照資源的欄位搜尋
sv-chain-type = 被參照的型別
sv-chain-none = — 不串接 —
sv-chain-leaf = 其搜尋參數
sv-chain-hint = 串接搜尋：上方的值會比對被參照資源的這個參數。
sv-text = 值
sv-composite-hint = 各部分須同時符合（以 $ 連接）。
sv-missing = 是否有值
sv-missing-off = 比對值
sv-missing-true = 沒有值（:missing=true）
sv-missing-false = 有值（:missing=false）
sv-apply = 套用
sv-prefix = 比較方式
sv-prefix-eq = 等於
sv-prefix-ne = 不等於
sv-prefix-gt = 大於
sv-prefix-lt = 小於
sv-prefix-ge = 大於等於
sv-prefix-le = 小於等於
sv-prefix-sa = 晚於開始
sv-prefix-eb = 早於結束
sv-prefix-ap = 約等於
sv-match = 比對方式
sv-match-default = 預設
sv-error-param = 請先選擇參數。
sv-error-empty = 請輸入值。
sv-error-number = 請輸入數字，例如 5.4。
sv-error-chain = 請選擇被參照的型別及其參數。
sv-value-control = 值輸入輔助
sv-param-info = 參數說明
sv-info-type = 型別
sv-info-modifiers = 修飾詞
sv-info-binding = 值集
sv-info-targets = 可參照型別

## Endpoint switcher (crates/ui/src/manager/switch.rs): the toast after a
## switch that could not keep the page exactly.
switch-notice-page = 此端點沒有該頁面 — 已改為顯示最接近的可用頁面。
switch-notice-unsupported = { $endpoint } 不支援 { $type } — 已改為顯示資源總覽。
switch-notice-missing = { $endpoint } 沒有 { $type }/{ $id } — 已改為顯示 { $type } 清單。
switch-notice-empty = { $endpoint } 目前沒有任何 { $type } 資源。

## CQL logic console (/ui/cql): the CQL in an endpoint's implementation guides.
nav-cql = CQL 邏輯
packages-cql-link = 檢視此套件的 CQL 邏輯
cql-title = CQL 邏輯
cql-lede = 此端點上的 Library、Measure、PlanDefinition 與 ActivityDefinition，以及它們之間的相依關係。
cql-back = CQL 邏輯
cql-degraded = 部分資源無法列出，關係圖可能不完整。
cql-package-unavailable = 套件篩選需要 IG 套件管理（HFS_ADMIN_UI）及讀取權限；目前顯示全部資源。
cql-package-invalid = 套件篩選格式須為 name#version；目前顯示全部資源。
cql-filter-text = 名稱或 URL
cql-filter-text-hint = 例如 Immunization、cqfmeasures
cql-filter-type = 類型
cql-filter-type-all = 全部類型（{ $count }）
cql-filter-package = 套件
cql-filter-apply = 篩選
cql-filter-reset = 重設
cql-engine-on = 僅有 CQL 的 Library 由已設定的 CQL 引擎編譯為 ELM。
cql-engine-off = 未設定 CQL 引擎（HFS_CQL_ENGINE_URL）：未附 ELM 的 Library 只顯示 CQL 原始碼。
cql-map-graph = 關係圖
cql-map-shown = 顯示 { $count } 筆
cql-map-too-big = 資源太多，無法繪製關係圖。請縮小篩選範圍。
cql-map-empty = 沒有可繪製的關係。
cql-legend = 圖例
cql-node-missing = 不在此端點
cql-graph-needs-js = 圖形需要 JavaScript；本頁的清單不需要。
cql-col-type = 類型
cql-col-name = 名稱
cql-col-canonical = Canonical
cql-col-status = 狀態
cql-col-deps = 參照
cql-empty = 沒有符合的 CQL 資源。
cql-rows-truncated = 只列出前 2,000 筆。請縮小篩選範圍以檢視其餘項目。
cql-library-lede = CQL Library
cql-open-editor = 在編輯器開啟
cql-field-url = Canonical URL
cql-field-using = 資料模型
cql-field-elm = ELM
cql-field-description = 說明
cql-field-used-by = 被使用於
cql-field-libraries = Library
cql-elm-embedded = 隨 Library 發布
cql-elm-engine = 由 CQL 引擎編譯
cql-elm-none = 無法取得
cql-elm-unavailable-engine = 無法取得 ELM：此 Library 未附 application/elm+json，且未設定 CQL 引擎（HFS_CQL_ENGINE_URL）。下方顯示原始碼與宣告。
cql-elm-unavailable-cql = 此 Library 沒有 CQL 原始碼（text/cql），也沒有可讀取的 ELM。
cql-graph-title = Define 相依圖
cql-define-pick = Define
cql-logic-title = 邏輯
cql-source-title = CQL 原始碼
cql-source-lines = { $count } 行
cql-no-source = 此 Library 沒有 CQL 原始碼。
cql-decl-title = 宣告
cql-decl-empty = 沒有宣告。
cql-decl-includes = 引入
cql-decl-valuesets = 值集
cql-decl-codes = 代碼
cql-decl-codesystems = 代碼系統
cql-decl-parameters = 參數
cql-decl-called = 別名 { $alias }
cql-decl-not-found = 不在此端點
cql-decl-expand = 展開
cql-decl-lookup = 查詢
cql-decl-default = 預設
cql-measure-lede = Measure 的族群及定義它們的 CQL。
cql-measure-scoring = 計分方式
cql-measure-improvement = 改善方向
cql-measure-type = 類型
cql-measure-group = 群組 { $group }
cql-measure-population = 族群
cql-measure-criteria = 準則
cql-measure-stratifier = 分層
cql-measure-supplemental = 補充資料
cql-measure-no-groups = 此 Measure 沒有定義群組。
cql-plan-lede = 計畫的動作、適用條件及其設定的值。
cql-plan-type = 類型
cql-plan-actions = 動作
cql-plan-action-count = { $count } 個動作
cql-plan-no-actions = 此 PlanDefinition 沒有定義動作。
cql-plan-untitled = 未命名動作
cql-plan-condition = 條件
cql-plan-dynamic = 設定
cql-plan-definition = 定義：
cql-plan-truncated = 只列出前 400 個動作。
cql-js-all-of = 須同時符合
cql-js-any-of = 符合任一
cql-js-not = 排除
cql-js-exists = 存在
cql-js-if = 若
cql-js-case = 依情況
cql-js-when = 當
cql-js-query = 查詢
cql-js-union = 聯集
cql-js-intersect = 交集
cql-js-except = 差集
cql-js-call = 呼叫
cql-js-op = 運算
cql-js-role-if = 若
cql-js-role-then = 則
cql-js-role-else = 否則
cql-js-role-case = 依
cql-js-role-when = 當
cql-js-role-from = 來源
cql-js-role-where = 條件
cql-js-role-return = 回傳
cql-js-role-with = 且有
cql-js-role-without = 且無
cql-js-role-such-that = 滿足
cql-js-role-let = 令
cql-js-role-sort = 排序
cql-js-join-and = 且
cql-js-join-or = 或
cql-js-loading = 正在讀取 Library 的 ELM…
cql-js-tree-empty = 在圖或清單中選取一個 define 以檢視其邏輯。
cql-js-tree-back = 返回
cql-js-expand-all = 全部展開
cql-js-collapse-all = 全部收合
cql-js-lines = 第 %start%–%end% 行
cql-js-open-page = 開啟
cql-js-reason-engine-not-configured = 無法取得 ELM：未設定 CQL 引擎。
cql-js-reason-no-cql = 無法取得 ELM：此 Library 沒有 CQL 原始碼。
cql-js-reason-engine-failed = CQL 引擎無法編譯此 Library：%message%
cql-js-error = 分析失敗：%message%
cql-js-missing = 此端點上找不到的引入：%list%
cql-js-translator-messages = 編譯器訊息
cql-js-source-embedded = 隨 Library 發布的 ELM
cql-js-source-engine = 由 CQL 引擎編譯的 ELM
cql-js-cached = 已快取
cql-js-meta-dataType = 資料類型
cql-js-meta-profile = Profile
cql-js-meta-codePath = 代碼路徑
cql-js-meta-valueSet = 值集
cql-js-meta-code = 代碼
cql-js-meta-library = Library
cql-js-meta-context = Context
cql-js-meta-url = URL
cql-js-kind-define = Define
cql-js-kind-function = 函式
cql-js-kind-external = 引入的 Library
cql-js-kind-retrieve = 資料需求
cql-js-graph-count = %defines% 個 define · %retrieves% 個資料需求 · %external% 個外部定義
cql-js-graph-empty = 此 Library 沒有任何定義。
cql-js-graph-find = 尋找 define
cql-js-details = 詳細資訊

# ---- Phase B data area (console UI consolidation, step 3) ----
history-feed-heading = 歷程紀錄
bulk-export-empty-title = 尚無匯出
bulk-export-empty-text = 您啟動的匯出會連同進度與檔案顯示在這裡。
bulk-export-basics = 基本資料
bulk-export-all-types-hint = 共 { $count } 種資源類型。取消勾選即可自選。
bulk-import-empty-title = 尚無提交
bulk-import-empty-text = 建立提交，即可將大量資料清單載入此端點。
bulk-import-detail-summary = 提交內容
sql-export-empty-title = 尚無 SQL 匯出
sql-export-empty-text = 將 ViewDefinition 與 SQL 查詢匯出為檔案；每個工作的進度與輸出都會顯示在這裡。
sql-export-subject-status-active = 使用中
sql-export-subject-status-draft = 草稿
sql-export-subject-status-retired = 已停用
sql-export-subject-status-unknown = 未知
sql-export-output-heading = 輸出
cap-page-summary = 第 { $from }–{ $to } 筆，共 { $total } 筆
cap-page-prev = 上一頁
cap-page-next = 下一頁
cmp-col-type = 資源類型
cmp-col-membership = 成員資格
cmp-col-params = 連結參數
packages-required-by = %count% 個套件依賴
packages-page-summary = 第 %from%–%to% 個，共 %total% 個
packages-page-prev = 上一頁
packages-page-next = 下一頁
packages-col-requested = 要求版本
packages-col-resolved = 解析結果
packages-show-all = 顯示全部 %count% 筆
packages-show-resources = 顯示資源
cql-artifacts-heading = 知識構件
cql-define-pick-placeholder = 選擇 define…
cql-decl-col-name = 名稱
cql-decl-col-value = 值
cql-decl-col-detail = 詳細資料

# ---- Phase C page templates ----
hts-detail-description = 說明
cql-filter-more = 篩選
bulk-export-col-name = 匯出
bulk-export-col-status = 狀態
bulk-export-col-progress = 進度
bulk-export-col-files = 檔案
bulk-export-col-actions = 動作
sp-facet-type-all = 所有類型
sp-facet-source-all = 所有來源
sp-filter-apply = 套用
packages-jobs-col-package = 套件
packages-jobs-col-kind = 工作
packages-jobs-col-status = 狀態
packages-jobs-col-when = 開始時間
packages-jobs-col-actions = 動作
packages-tab-jobs = 工作
packages-toolbar-label = 篩選套件
packages-install-open = 安裝套件
packages-install-title = 安裝套件
packages-install-ways = 安裝方式
packages-way-search = 搜尋套件庫
packages-way-name = 名稱與版本
packages-search-registry = 以名稱、標題或 canonical 搜尋套件…
packages-search-hint = 結果來自 FHIR 套件庫；套件來源關閉時，來自市集索引。
packages-search-start = 輸入至少兩個字元以搜尋。
packages-search-empty = 沒有符合的套件。
packages-choose = 選擇
packages-review-plan = 檢視安裝計畫
packages-step-plan = 計畫
packages-step-confirm = 確認
packages-preview-badge = 預覽（未安裝）
packages-preview-lede = 目前尚未安裝任何內容。請檢視計畫與選項；在最後一步按下確認後才會開始安裝。
packages-col-action = 動作
packages-col-actions = 操作
packages-col-required-by = 需求來源
packages-col-skip = 略過
packages-col-publisher = 發布單位
packages-col-latest = 最新版本
packages-col-date = 發布日期
packages-next-options = 下一步：選項
packages-next-confirm = 下一步：確認
packages-confirm-title = 準備安裝 — 尚未安裝
packages-confirm-lede = 按下方的安裝按鈕後，下列套件與資源才會寫入此端點。
packages-confirm-replanning = 正在依這些選項更新計畫…
packages-confirm-install = 安裝 %packages% 個套件（%resources% 項資源）
packages-confirm-install-one = 安裝 1 個套件（%resources% 項資源）
packages-nothing-to-install = 沒有要安裝的內容：計畫中的套件都已安裝。
packages-fact-package = 套件
packages-fact-packages = 將安裝的套件
packages-fact-hfs = 寫入本伺服器的資源
packages-fact-hts = 寫入術語伺服器
packages-yes = 是
packages-no = 否
packages-wizard-installing = 安裝 %package%
packages-wizard-removing = 移除 %package%
packages-wizard-waiting = 等待第一個套件…
packages-progress-close-note = 可以關閉此視窗：安裝會在背景繼續，並顯示在「工作」中。
packages-continue-install = 繼續安裝
packages-preview-notice-title = 安裝尚未完成
packages-preview-notice = 已預覽 %package% 的安裝計畫，但尚未安裝任何內容。
packages-discard-preview = 捨棄預覽
packages-discard-hint = 捨棄後無法復原：此預覽將不能再繼續安裝。因為尚未安裝任何內容，不會刪除任何資源。
packages-job-discarded = 已捨棄
packages-job-consumed = 已安裝
packages-job-superseded = 已被取代
packages-plan-step = 步驟 1 · 預覽（%when%）：%packages% 個套件 · 本伺服器 %hfs% 筆資源 · 術語伺服器 %hts% 筆
packages-plan-step-gone = 步驟 1 · 預覽：此伺服器已不再保留
packages-kind-discarded = 已結束的預覽
packages-discarded-toast = 已捨棄 %package% 的預覽，未安裝任何內容。
packages-discard-all = 清除已完成的預覽（%count%）
packages-discard-all-toast = 已捨棄 %count% 個預覽，未安裝任何內容。
packages-discard-failed = 無法捨棄預覽：%detail%
packages-cancel-requested = 正在取消 %package% 的安裝…
packages-cancel-failed = 無法取消：%detail%
packages-result-cancelled-none = 已取消，尚未寫入任何資源。
packages-filter-status = 狀態
packages-status-all = 所有狀態
packages-status-requested = 直接安裝
packages-status-dependency = 相依套件
packages-status-update = 可更新
packages-status-problem = 失敗或未完成
packages-state-update = 可更新 %version%
packages-installed-empty-title = 尚未安裝任何套件
packages-installed-empty-text = 從套件庫、依名稱與版本，或從 .tgz 檔安裝實作指引。
packages-installed-none-match = 沒有符合這些篩選條件的已安裝套件。
packages-detail = 詳細資料
packages-facets = 篩選
packages-facets-hide = 隱藏篩選
packages-facets-show = 顯示篩選
packages-facet-all = 全部
packages-facet-more = 顯示全部（%count%）
packages-facet-less = 顯示較少
packages-filter-clear = 清除篩選
packages-jobs-search = 依套件搜尋工作…
packages-market-fhir-endpoint = 此端點的 FHIR 版本
packages-market-all-fhir = 所有 FHIR 版本
packages-market-all-countries = 所有國家
packages-market-all-categories = 所有類別
packages-market-all-publishers = 所有發布者
packages-country-uv = 國際
packages-market-detail-versions = 版本
packages-market-detail-deps = 相依套件會在安裝計畫中列出，安裝前即可檢視。
packages-install-latest = 安裝 %version%
packages-not-installed = 未安裝
packages-latest-tag = 最新
packages-pagination = 分頁
packages-jobs-col-progress = 進度
packages-jobs-col-resources = 資源
packages-jobs-col-duration = 耗時
packages-jobs-col-errors = 錯誤
packages-jobs-filter-kind = 類型
packages-kind-all = 所有工作
packages-jobs-count = 共 %count% 項工作
packages-jobs-none-match = 沒有此類型的工作。
packages-job-view = 檢視
packages-duration-s = %s% 秒
packages-duration-m = %m% 分 %s% 秒
packages-detail-no-resources = 此套件沒有寫入任何資源。
packages-detail-versions = 版本
packages-detail-versions-sub = 本端點已安裝與套件庫已發布的版本
packages-detail-versions-unavailable = 套件庫無法列出版本：%detail%
packages-version-this = 此版本
packages-version-available = 可安裝
packages-res-browse-package = 在資源中開啟
packages-opt-mode-upgrade-title = 升級
packages-opt-mode-side-title = 並存
packages-opt-policy-newer-title = 較新版本即可
packages-opt-policy-exact-title = 完全依指定版本
packages-opt-terminology-auto-title = 術語伺服器
packages-opt-terminology-hfs-title = 本伺服器
packages-opt-terminology-both-title = 兩者
