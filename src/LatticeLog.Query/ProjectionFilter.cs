using LatticeLog.Storage.Codecs;

namespace LatticeLog.Query;

internal static class ProjectionFilter
{
    public static RecordProjection? TryCreate(Expr expr, ulong? cursor, SortOrder order)
    {
        var time = (Min: long.MinValue, Max: long.MaxValue);
        var severity = (Min: 0L, Max: (long)SeverityExtensions.MaxNumber);
        try
        {
            if (!Read(expr, ref time, ref severity) || time.Min > time.Max || severity.Min > severity.Max)
                return null;
        }
        catch (QuerySyntaxException)
        {
            // Leave the timing and wording of an invalid predicate to the ordinary evaluator.
            return null;
        }
        return new(time.Min, time.Max, (uint)severity.Min, (uint)severity.Max, cursor, order == SortOrder.Descending);
    }

    private static bool Read(Expr expr, ref (long Min, long Max) time, ref (long Min, long Max) severity)
        => expr switch
        {
            TrueExpr => true,
            AndExpr both => Read(both.Left, ref time, ref severity) && Read(both.Right, ref time, ref severity),
            CompareExpr { Field.Kind: BuiltinField.Time, Value.Raw: not null } c => Add(ref time, c.Op, Evaluator.ParseTime(c.Value)),
            CompareExpr { Field.Kind: BuiltinField.Severity, Value.Raw: not null } c => Add(ref severity, c.Op, (long)Evaluator.ParseSeverity(c.Value)),
            _ => false,
        };

    private static bool Add(ref (long Min, long Max) bounds, CompareOp op, long value)
    {
        switch (op)
        {
            case CompareOp.Eq:
                bounds.Min = Math.Max(bounds.Min, value);
                bounds.Max = Math.Min(bounds.Max, value);
                return true;
            case CompareOp.Ge: bounds.Min = Math.Max(bounds.Min, value); return true;
            case CompareOp.Le: bounds.Max = Math.Min(bounds.Max, value); return true;
            case CompareOp.Gt when value != long.MaxValue: bounds.Min = Math.Max(bounds.Min, value + 1); return true;
            case CompareOp.Lt when value != long.MinValue: bounds.Max = Math.Min(bounds.Max, value - 1); return true;
            default: return false;
        }
    }
}
