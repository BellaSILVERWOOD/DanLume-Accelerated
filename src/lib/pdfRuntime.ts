// 按需导入。首次登录、日历和非 PDF 附件均可独立于 PDF.js 启动。
import { getDocument, GlobalWorkerOptions } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

GlobalWorkerOptions.workerSrc = workerUrl;
export { getDocument };
