# image-forge

Công cụ chuyển đổi ảnh miễn phí chạy ngay trong trình duyệt: lõi Rust biên dịch sang WebAssembly, kèm một Cloudflare Worker nhỏ để đếm số liệu ẩn danh theo ngày.

Đang trong quá trình phát triển.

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

English version: [README.md](README.md)
