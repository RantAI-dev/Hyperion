export function LoadMore({
  hasNext,
  isLoading,
  onClick,
}: {
  hasNext: boolean;
  isLoading: boolean;
  onClick: () => void;
}) {
  if (!hasNext) return null;
  return (
    <div className="table-foot">
      <button
        type="button"
        className="btn btn-sm"
        onClick={onClick}
        data-loading={isLoading}
        disabled={isLoading}
      >
        Load more
      </button>
    </div>
  );
}
