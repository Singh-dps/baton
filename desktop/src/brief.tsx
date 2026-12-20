export function Brief({ source }: { source: string }) {
  const text = source.replace(/^<!-- baton-capsule: [\d-]+ -->\s*/, "").trim();
  if (!text || text.startsWith("No handoff")) {
    return <p className="quiet">No handoff has been written for this workspace yet.</p>;
  }
  const blocks = text.split(/\n(?=#{1,3} )/);
  return (
    <article className="brief">
      {blocks.map((block) => {
        const [first, ...rest] = block.trim().split("\n");
        const heading = first.replace(/^#{1,3}\s*/, "");
        const body = rest.join("\n").trim();
        return (
          <section key={heading}>
            <h3>{heading}</h3>
            {body ? <p>{body}</p> : null}
          </section>
        );
      })}
    </article>
  );
}
