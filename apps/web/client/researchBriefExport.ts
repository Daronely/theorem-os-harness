export function downloadResearchFile(filename: string, content: string, type: string) {
  const url = URL.createObjectURL(new Blob([content], { type })),
    anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = filename;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
