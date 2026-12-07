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
- Bảng `<style>` trong SVG chỉ được dùng một tập con CSS đơn giản (bộ chọn theo thẻ, class, id, thuộc tính, các pseudo-class kiểu `:first-child`, tối đa 3 tổ hợp, chỉ `@import`, `@font-face` và `@media`, trong đó các quy tắc của `@media` bị bỏ qua như trình vẽ); `@keyframes`, `@supports` và mọi thứ khác bị từ chối thay vì bỏ qua. Giá trị khai báo không được chứa `*`, dấu `!` khác `!important`, hay ngoặc lồng nhau; chữ không phải ASCII được dùng trong chú thích và giá trị (ví dụ `font-family: 'Be Vietnam Pro'`), không được dùng trong bộ chọn. Thuộc tính `style` nội tuyến không bị ảnh hưởng.
- Đầu vào SVG được vẽ theo chiều rộng yêu cầu (mặc định 1024 px) trên khung tối đa 16 megapixel; tài liệu có bộ lọc, diện tích tô, nét đứt hoặc bảng CSS quá tốn kém để vẽ sẽ bị từ chối.

English version: [README.md](README.md)
