# image-forge

[![CI](https://github.com/havv-workspaces/rust-image-forge/actions/workflows/ci.yml/badge.svg?branch=dev)](https://github.com/havv-workspaces/rust-image-forge/actions/workflows/ci.yml)

Công cụ chuyển đổi ảnh miễn phí chạy ngay trong trình duyệt: lõi Rust biên dịch sang WebAssembly, kèm một Cloudflare Worker nhỏ để đếm số liệu ẩn danh theo ngày. Giấy phép MIT.

**Ảnh không bao giờ rời khỏi thiết bị của bạn. Chúng tôi không lưu và không ghi log địa chỉ IP.**

Mọi bước giải mã, quản lý màu, đổi kích thước và mã hoá đều chạy trong trình duyệt của bạn (WebAssembly). Phần mã chạy trên máy chủ duy nhất là Worker đếm số liệu mô tả bên dưới; nó chỉ nhận tên định dạng và cờ thành công/thất bại, không bao giờ nhận ảnh, tên tệp hay kích thước.

## Định dạng được hỗ trợ

Khả năng đọc và ghi của lõi Rust (`crates/core`), được kiểm tra bằng bài test chuyển đổi qua mọi cặp (11 nguồn đọc được x 11 đích ghi được = 121 cặp).

| Định dạng | Đọc | Ghi | Ghi chú |
|---|---|---|---|
| JPEG | có | có | |
| PNG | có | có | |
| WebP | có | có | Lõi ghi WebP không mất dữ liệu; ứng dụng web có thể dùng bộ mã hoá của trình duyệt cho WebP có nén mất dữ liệu (`prepare`) |
| AVIF | không | có | Đầu vào do trình duyệt giải mã rồi đưa điểm ảnh sang (`convertRgba`); đầu ra tối đa 16 megapixel |
| GIF | có | có | Chỉ khung hình đầu tiên của ảnh động |
| BMP | có | có | |
| ICO | có | có | Đầu ra tối đa 256x256 |
| TIFF | có | có | |
| TGA | có | có | Không nhận diện được tệp thiếu phần chân v2 |
| QOI | có | có | |
| PNM | có | có | |
| SVG | có | không | Chỉ làm đầu vào; xem giới hạn SVG bên dưới |

## Giới hạn

- Kích thước tệp: 50 MB. Kích thước ảnh: 50 megapixel. Cả hai được kiểm tra từ phần đầu tệp trước khi cấp phát bất kỳ bộ đệm điểm ảnh nào.
- Đầu ra AVIF: tối đa 16 megapixel (mã hoá chậm).
- Nguồn SVG: tối đa 2 MiB. Tài liệu mà trình vẽ không xử lý được với chi phí hợp lý sẽ bị từ chối kèm thông báo lỗi rõ ràng: thực thể DTD, lồng quá sâu, tham chiếu vòng, mở rộng `<use>`/marker quá lớn, bảng CSS ngoài tập con được hỗ trợ, `id` trùng nhau và `id`/`href` có namespace. Văn bản không được vẽ và ảnh ngoài hay ảnh nhúng không bao giờ được tải. Chi tiết ở "Giới hạn đã biết (core)" và "Giới hạn với SVG".
- Bộ nhớ wasm: bộ nhớ tuyến tính của module tối đa 2 GiB.
- Thiết bị di động: trình duyệt có thể từ chối tăng bộ nhớ wasm ở mức thấp hơn nhiều so với 2 GiB, nhất là Safari trên iOS và thiết bị ít RAM. Khi đó ứng dụng báo "hết bộ nhớ" và gợi ý thu nhỏ ảnh. Ảnh rất lớn và đầu ra AVIF nên làm trên máy tính để bàn.
- Metadata (EXIF, XMP, GPS, ICC) luôn bị loại bỏ; hướng xoay EXIF được áp vào điểm ảnh trước đó.

## Kiến trúc

```
  repo web (giao diện, không nằm trong repo này)
     |  tải các tệp của bản phát hành rồi đưa vào vendor/
     v
  +-------------------+        +----------------------------+
  | crates/wasm       |        | crates/worker              |
  | lớp kết nối       |        | Cloudflare Worker + D1     |
  | wasm-bindgen      |        | POST /api/events           |
  +---------+---------+        +-------------+--------------+
            |                                |
            v                                v
  +-------------------+        +----------------------------+
  | crates/core       |        | crates/stats               |
  | probe, giải mã,   |        | phân tích chặt và gộp      |
  | màu, đổi kích     |        | số liệu sự kiện            |
  | thước, mã hoá     |        | (thuần, test native được)  |
  +-------------------+        +----------------------------+
```

- `crates/core`: quy trình chuyển đổi, không I/O, không `unsafe`.
- `crates/wasm`: lớp mỏng `wasm-bindgen` bọc `core`; build bằng `wasm-pack` thành gói mà trình duyệt tải.
- `crates/stats`: kiểm tra và gộp các sự kiện đếm ẩn danh.
- `crates/worker`: lớp mỏng `workers-rs` bọc `stats` và D1.
- Ứng dụng web nằm ở repo riêng và dùng các tệp của bản phát hành của repo này.

## Phát hành

Bản phát hành GitHub `vX.Y.Z` được `.github/workflows/release.yml` tạo từ nhánh `main` khi phiên bản trong `[workspace.package]` chưa có tag. Các tệp đính kèm: `image-forge-wasm-vX.Y.Z.tgz` (gói `wasm-pack`), `image-forge-worker-vX.Y.Z.tgz` (`build/` và `migrations/`) và `SHA256SUMS`. Các tệp nén được tạo theo cách tái lập được (tên sắp xếp, thời gian và chủ sở hữu cố định).

## Giới hạn đã biết (core)

- Metadata (EXIF, XMP, GPS, ICC) luôn bị loại bỏ; hướng xoay EXIF được áp vào điểm ảnh trước đó.
- Hồ sơ màu ICC dạng RGB được chuyển sang sRGB bằng `qcms`. Hồ sơ ICC v4 dạng LUT, CMYK, ảnh xám (và hồ sơ lớn hơn 1 MiB) bị bỏ qua, nên các ảnh đó được coi là sRGB.
- GIF / PNG / WebP động: chỉ chuyển khung hình đầu tiên.
- Đầu vào SVG: không vẽ `<text>` (không kèm phông chữ), không bao giờ tải ảnh ngoài hoặc ảnh nhúng (`<image>`). Tài liệu có thực thể DTD, lồng quá sâu, tham chiếu vòng hoặc mở rộng `<use>`/marker quá lớn sẽ bị từ chối.
- Không nhận diện được tệp TGA thiếu phần chân v2 (TGA không có byte nhận dạng); TGA xuất ra luôn có phần chân này.
- ICO xuất ra tối đa 256x256.
- AVIF xuất ra tối đa 16 megapixel (mã hoá chậm); ảnh lớn hơn cần thu nhỏ trước.
- Đầu vào SVG tối đa 2 MiB; SVG quá phức tạp bị từ chối, và các lần vẽ quá nặng sẽ bị bộ giám sát (watchdog) của ứng dụng ngắt.
- Bảng `<style>` trong SVG chỉ được dùng một tập con CSS đơn giản (bộ chọn theo thẻ, class, id, thuộc tính, các pseudo-class kiểu `:first-child`, tối đa 3 tổ hợp, chỉ `@import`, `@font-face` và `@media`, trong đó các quy tắc của `@media` bị bỏ qua như trình vẽ); `@keyframes`, `@supports` và mọi thứ khác bị từ chối thay vì bỏ qua. Giá trị khai báo không được chứa `*`, dấu `!` khác `!important`, hay ngoặc lồng nhau; chữ không phải ASCII được dùng trong chú thích và giá trị (ví dụ `font-family: 'Be Vietnam Pro'`), không được dùng trong bộ chọn. Thuộc tính `style` nội tuyến không bị giới hạn bởi ngữ pháp này.
- Đầu vào SVG được vẽ theo chiều rộng yêu cầu (mặc định 1024 px) trên khung tối đa 16 megapixel; tài liệu có bộ lọc, diện tích tô, nét đứt hoặc bảng CSS quá tốn kém để vẽ sẽ bị từ chối.

### Giới hạn với SVG

- Tệp SVG tối đa 2 MiB.
- Bảng CSS phải dùng tập con ở trên, tối đa 4000 khai báo và 2000 bộ chọn.
- Trình vẽ sao chép thuộc tính, giá trị khai báo và văn bản vào từng thể hiện phần tử, và mỗi bản sao `<use>` là thêm một thể hiện. Bộ nhớ cho phần này bị giới hạn ở 200 MiB: khoảng 85 byte mỗi thuộc tính, cộng với mọi giá trị khai báo từ bảng CSS và thuộc tính `style`. `font` tính như 14 khai báo; `marker` tính như 3, và giá trị của nó bị chép 3 lần. Một số tệp xuất lớn bị từ chối vì giới hạn này, ví dụ 1000 class x 2 khai báo trên 3000 path, hoặc một bản đồ 20.000 phần tử với 200 class x 3 khai báo.
- Tham chiếu `href` và `url(#...)` được phân tích theo đúng ngữ pháp của trình vẽ (id có thể kết thúc bằng tab hoặc dấu cách không ngắt), và mọi bản sao chúng tạo ra đều được tính. Một số tài liệu bị từ chối vì quá phức tạp, do trình vẽ có thể phân giải liên kết của chúng theo cách khác: giá trị `id` trùng nhau, thuộc tính `id` hoặc `href` có namespace (như `xml:id` hay `s:href`; `xlink:href` thì không sao), và `url (...)` có khoảng trắng trước dấu ngoặc.
- Văn bản không được vẽ. Tài liệu bị từ chối khi văn bản bên trong các phần tử `<text>`, tính cả các bản sao `<use>` và `<tref>`, vượt quá 2 MiB, hoặc khi có hơn 1000 bản sao `<tref>`.
- Dữ liệu path tối đa khoảng 5 triệu đỉnh, tính cả các bản sao `<use>`.
- Các lần vẽ qua được mọi bước kiểm tra nhưng vẫn quá nặng có thể bị bộ giám sát (watchdog) của ứng dụng ngắt.
- Trong mọi trường hợp, ứng dụng hiển thị một thông báo lỗi rõ ràng thay vì bị treo.

## API wasm (`image-forge-wasm`)

Build bằng `wasm-pack build crates/wasm --target web --release`; kiểu TypeScript nằm trong `pkg/image_forge_wasm.d.ts`.

- `formats(): FormatInfo[]`: `{ name, mime, extension, read, write }` cho mọi định dạng. AVIF có `read: false`: trình duyệt giải mã AVIF rồi đưa điểm ảnh cho `convertRgba`.
- `probe(bytes): { format, width, height, animated }`: chỉ đọc phần đầu tệp, không giải mã điểm ảnh.
- `convert(bytes, options): Uint8Array`
- `prepare(bytes, options): { width, height, rgba }`: điểm ảnh RGBA8 sRGB, dùng cho bộ mã hoá của trình duyệt (WebP có nén mất dữ liệu qua `OffscreenCanvas`).
- `convertRgba(rgba, width, height, options): Uint8Array`: `rgba` phải dài đúng `width * height * 4` byte.
- `bytes` và `rgba` phải là `Uint8Array` (hoặc `Uint8ClampedArray`); kiểu khác bị coi là `corrupt`. Tệp lớn hơn 50 MB bị từ chối trước khi được chép vào bộ nhớ wasm. `width` và `height` phải là số nguyên.
- `options` là một object thuần `{ target, quality?, maxWidth?, maxHeight?, background?, svgWidth? }`; bắt buộc có `target`.
- Khi lỗi, hàm ném ra một `Error` có `message` là một mã cố định: `too_large`, `too_many_pixels`, `unknown_format`, `unsupported`, `corrupt`, `encode_failed`, hoặc `bad_options` (đối tượng options sai cấu trúc hoặc sai kiểu). Thông báo lỗi không bao giờ chứa dữ liệu đầu vào.
- Giới hạn cố định: 50 MB mỗi tệp, 50 megapixel mỗi ảnh.

### Bộ nhớ và tốc độ

- Bộ nhớ tuyến tính của module tối đa 2 GiB. Chuyển một ảnh nhiễu 50 megapixel sang PNG cần khoảng 1,2 GiB (đo bằng Node: 19.685 trang).
- Nếu một lần chuyển đổi hết bộ nhớ, lời gọi ném ra `WebAssembly.RuntimeError` (trap). Hãy bỏ instance module đó (worker) và tạo instance mới.
- Bộ nhớ wasm không bao giờ co lại. Một instance đã chạy một lần chuyển đổi 50 megapixel sẽ giữ lượng bộ nhớ đó, và nhiều lần chuyển đổi lớn liên tiếp trong cùng instance vẫn có thể bị trap. Ứng dụng web thay worker sau mỗi việc lớn.
- Trình duyệt có thể từ chối tăng bộ nhớ ở mức thấp hơn nhiều so với 2 GiB, nhất là Safari trên iOS và thiết bị ít RAM. Khi đó sẽ có `RangeError` hoặc trap; ứng dụng báo "hết bộ nhớ" và gợi ý thu nhỏ ảnh.
- Mã hoá AVIF chậm: khoảng 3 giây cho mỗi megapixel trong một lần đo bằng Node trên máy để bàn, nên một ảnh AVIF 16 megapixel mất khoảng 50 giây.

## Worker thống kê (`image-forge-worker`)

Đây là phần duy nhất chạy trên máy chủ. Nó chỉ đếm số lần chuyển đổi theo từng cặp định dạng và theo ngày.

- `POST /api/events`: một mảng JSON gồm tối đa 50 phần tử `{src, dst, ok}`, tối đa 8 KiB, chấp nhận mọi Content-Type. Trả `204` với body rỗng; `400` nếu lô dữ liệu sai định dạng, `413` nếu body lớn hơn 8 KiB. Mọi bộ đếm được ghi trong một batch D1; một cron hằng ngày xoá các dòng cũ hơn 7 ngày.
- Các method khác trên `/api/events` (kể cả `HEAD` và `OPTIONS`): `405` kèm `Allow: POST`. Không có CORS: endpoint chỉ dùng cùng origin.
- Mọi đường dẫn khác, kể cả `/api/events/` và `/API/events` (so khớp chính xác, phân biệt hoa thường): `404`.
- Mọi phản hồi đều có body rỗng và các header `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store` và `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'`.

### Triển khai

Worker không phục vụ file tĩnh. Nền tảng phục vụ asset TRƯỚC khi Worker chạy, nên cấu hình wrangler của repo UI phải đặt `[assets]` với `directory = "dist"`, `run_worker_first = ["/api/*"]` và `not_found_handling = "single-page-application"` (hoặc theo quyết định của repo UI). Không cần `binding` cho assets để phục vụ file. Với cấu hình này, các request trang và asset thông thường không bao giờ gọi Worker và không tính vào hạn mức miễn phí 100.000 request mỗi ngày của Workers. `wrangler.toml` trong repo này chỉ dùng để phát triển local; id thật của cơ sở dữ liệu D1 do chủ dự án tạo và nằm trong cấu hình triển khai.

### Quyền riêng tư và vận hành

- Ứng dụng không bao giờ đọc hay lưu địa chỉ IP, User-Agent, Referer hay Origin. Nó chỉ đọc đường dẫn, method, `Content-Length` và body của request. `clippy.toml` và một test quét mã nguồn bảo đảm điều này.
- Log riêng của Cloudflare ở edge, tường lửa và phần analytics nằm ngoài tầm kiểm soát của ứng dụng.
- Observability của Workers đã tắt (`[observability] enabled = false`) và mã nguồn không ghi log gì. Nếu Worker bị crash, panic hook của SDK có thể ghi một thông báo chung, không chứa dữ liệu request, ra live tail của chủ dự án (`wrangler tail`).
- Hạn mức miễn phí của D1 tính theo tài khoản: 100.000 dòng ghi mỗi ngày. Khoảng 2.000 request lạm dụng (mỗi request tối đa 50 dòng) là dùng hết; sau đó việc ghi thất bại mà không báo lỗi và endpoint vẫn trả `204` (bộ đếm chỉ là best-effort). Nên thêm một quy tắc rate limiting của Cloudflare cho `POST /api/events` (gói miễn phí cho phép một quy tắc). Cloudflare áp dụng quy tắc này ở edge, không phải mã nguồn này.
- Kích thước bundle, đo ngày 2026-12-08 (`worker-build --release`, worker-build 0.9.0, wasm-opt version 130): `index_bg.wasm` nặng 236.767 byte (81.050 byte khi nén gzip -9), `index.js` nặng 23.516 byte (6.111 byte khi nén gzip -9). Giới hạn của gói Workers miễn phí là 3 MB sau khi nén gzip.

## Phát triển

- Test native: `cargo test --workspace`
- Gói wasm: `wasm-pack build crates/wasm --target web --release` (kết quả ở `crates/wasm/pkg/`). Bản wasm dùng SIMD (`simd128`, đặt trong `.cargo/config.toml`), `crates/wasm/build.rs` giới hạn bộ nhớ tuyến tính ở 2 GiB (`--max-memory`), và wasm-pack chạy `wasm-opt -O3`. Biến môi trường `RUSTFLAGS` hoặc `CARGO_ENCODED_RUSTFLAGS` sẽ thay thế các cờ trong `.cargo/config.toml`: đừng đặt biến này khi build wasm, hoặc phải thêm `-C target-feature=+simd128` vào đó.
- Test wasm: `wasm-pack test --node --release crates/wasm` (không có `--release` thì test 50 megapixel bị bỏ qua vì quá chậm). Các test chỉ dùng byte nên chạy được bằng Node.
- Test gói JS, sau khi build release: `node --test crates/wasm/tests/glue.test.mjs`. Các test này cũng kiểm tra module đã build có giới hạn 2 GiB và được biên dịch với SIMD.
- Kích thước gói, đo ngày 2026-12-08 (phiên bản 0.1.0, Rust 1.100.1, wasm-bindgen 0.2.130, wasm-opt version 130): `image_forge_wasm_bg.wasm` nặng 3.303.005 byte, còn 1.192.118 byte khi nén gzip (mức mặc định).
- Worker, chỉ chạy local (không cần tài khoản Cloudflare): `wrangler d1 migrations apply DB --local`, sau đó `wrangler dev --local --port 8787 --test-scheduled` (bước build của nó chạy `worker-build --release crates/worker`; kết quả ở `crates/worker/build/`), rồi `node scripts/smoke-worker.mjs http://127.0.0.1:8787`. Script smoke xoá sạch bảng `daily_stats` LOCAL, kiểm tra mã trạng thái, header và số đếm chính xác trong D1, rồi chạy cron dọn dẹp. Lần chạy gần nhất: wrangler 4.171.0, ngày 2026-12-08. worker-build sẽ tự tải wasm-bindgen, esbuild và wasm-opt, trừ khi `WASM_BINDGEN_BIN`, `ESBUILD_BIN` và `WASM_OPT_BIN` trỏ tới bản đã cài.

### Build và test trên Windows (không cần Docker)

Mọi thứ chạy native (PowerShell hoặc Git Bash). Cần có: Rust 1.100.1 với target `wasm32-unknown-unknown` (ghim trong `rust-toolchain.toml`; rustup tự cài khi dùng lần đầu), `cargo install --locked wasm-pack --version 0.15.1`, `cargo install --locked worker-build --version 0.9.0`, `cargo install --locked cargo-deny --version 0.22.3` (các phiên bản CI dùng), Node.js 22 trở lên, và `wrangler` (npm) để chạy Worker local. Thư mục build mặc định là `./target` và lớn rất nhanh (đủ bộ debug, release và wasm32 từng đạt khoảng 33 GB trước khi `[profile.dev]` được giảm xuống `debug = "line-tables-only"`), nên hãy chọn chỗ đặt: ổ cơ chạy build chậm hơn, ổ hệ thống nhỏ thì dễ đầy. Có thể trỏ `CARGO_TARGET_DIR` sang ổ còn nhiều chỗ, ví dụ `CARGO_TARGET_DIR=D:/cargo-target/image-forge`.

Dọn bằng `make size` (dung lượng theo từng profile), `make clean-old` (bỏ cache incremental và profile debug của wasm32, vì dựng lại rẻ) hoặc `make clean` (xoá cả thư mục build; lần build sau biên dịch lại toàn bộ). Hãy dừng build đang chạy trước; các lệnh này từ chối chạy khi phát hiện `cargo` đang hoạt động (nếu nền tảng cho phép phát hiện).

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
wasm-pack build crates/wasm --target web --release
wasm-pack test --node --release crates/wasm
node --test crates/wasm/tests/glue.test.mjs
cargo clippy -p image-forge-worker --target wasm32-unknown-unknown -- -D warnings
worker-build --release crates/worker
node scripts/smoke-worker.mjs http://127.0.0.1:8787   # khi `wrangler dev --local` đang chạy, xem ở trên
```

Test trong trình duyệt (Chrome hoặc Edge qua WebDriver) CHƯA được thiết lập: các test wasm chỉ chạy bằng Node. Có thêm hay không là quyết định còn mở của chủ dự án, nên không có nội dung nào trong repo này khẳng định đã có độ phủ test trên trình duyệt.

### CI

`.github/workflows/ci.yml` chạy mỗi lần push lên `dev` và với pull request: `check` (định dạng, clippy, test, `cargo deny`), `wasm` (build gói, `wasm-pack test --node`, test gói JS kiểm tra giới hạn bộ nhớ 2 GiB và SIMD, kiểm tra phiên bản), `worker` (clippy cho wasm32, `worker-build`, giới hạn kích thước bundle 2,5 MiB sau gzip, và smoke test wrangler local, không dùng secret, không đăng nhập) và `fuzz` (`cargo-fuzz` nightly, mỗi mục tiêu `probe`, `convert`, `stats_parse_events` chạy 60 giây; đầu vào gây crash được tải lên dưới dạng artifact). Việc phát hành không bị chặn bởi `fuzz`. Các workflow dùng token chỉ đọc, mọi action được ghim bằng commit SHA, và Dependabot (hằng tuần, gộp cập nhật minor và patch) giữ cho các ghim, các dependency Cargo và `fuzz/` luôn mới.

## Benchmark

Trích từ [docs/benchmarks.md](docs/benchmarks.md), nơi có phương pháp đo và các bảng đầy đủ. Đây là số liệu native (x86-64 Windows, bản release) đo trên một máy: AMD Ryzen 5 5600X (6 nhân, 12 luồng), khoảng 32 GiB RAM, Windows 11 Pro 10.0.26300, rustc 1.100.1, commit e3e41ae (cây làm việc có thêm phần benchmark và fuzz), ngày 2026-12-08. Mã chuyển đổi chạy đơn luồng. Chỉ nên coi là bậc độ lớn, không phải cam kết; trình duyệt chạy cùng mã đó dưới dạng WebAssembly, chậm hơn theo một hệ số gần như không đổi nhưng hệ số này chưa được đo cho hầu hết các định dạng.

| Benchmark | Đầu vào | Đầu ra | Thời gian (ước lượng tốt nhất) |
|---|---|---|---|
| `jpeg_12mp_to_webp` | JPEG 4000x3000 (12 MP) | WebP (không mất dữ liệu) | 146,7 ms |
| `jpeg_12mp_to_jpeg_q80` | JPEG 4000x3000 | JPEG, chất lượng 80 | 394,3 ms |
| `jpeg_12mp_to_png` | JPEG 4000x3000 | PNG | 158,2 ms |
| `png_12mp_resize_to_1600_wide` | PNG 4000x3000 | PNG 1600x1200 | 340,3 ms |
| `probe_12mp_jpeg_header_only` | JPEG 4000x3000 | không có (chỉ `probe`) | 565 us |
| `png_4mp_to_avif` | PNG 2000x2000 (4 MP) | AVIF, speed 6, chất lượng 80 | 7,40 s |

Bộ nhớ heap đỉnh của một lần gọi `convert` native: 99,2 MiB cho JPEG 12 MP sang PNG và 396,5 MiB cho JPEG 48 MP sang PNG.

## Bảo mật

Xem [SECURITY.md](SECURITY.md) để biết các phiên bản được hỗ trợ và cách báo lỗ hổng riêng tư qua tính năng báo cáo lỗ hổng riêng tư của GitHub.

## Đóng góp

Xem [CONTRIBUTING.md](CONTRIBUTING.md).

## Giấy phép

MIT, xem [LICENSE](LICENSE). Copyright (c) 2026 Vu Van Ha.

English version: [README.md](README.md)
