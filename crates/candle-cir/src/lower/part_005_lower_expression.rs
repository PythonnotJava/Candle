impl<'a> FunctionBuilder<'a> {
    fn lower_expression(&mut self, expression: &Expression) -> Result<ValueId, LowerError> {
        match expression {
            Expression::Const { .. }
            | Expression::Await { .. }
            | Expression::Lambda { .. }
            | Expression::Closure { .. }
            | Expression::CellNew { .. }
            | Expression::CellGet { .. }
            | Expression::CellSet { .. }
            | Expression::ClosureSelf { .. }
            | Expression::ClosureCapture { .. }
            | Expression::NamedArgument { .. }
            | Expression::TypeApply { .. } => self.lower_expression_group_1(expression),
            Expression::Integer { .. }
            | Expression::Float { .. }
            | Expression::Bool { .. }
            | Expression::Character { .. }
            | Expression::FormattedString { .. }
            | Expression::String { .. }
            | Expression::Null { .. }
            | Expression::ListLiteral { .. }
            | Expression::MapLiteral { .. }
            | Expression::Name(_)
            | Expression::Member { .. }
            | Expression::SafeIndex { .. }
            | Expression::Index { .. }
            | Expression::TypeAssert { .. }
            | Expression::SafeMember { .. }
            | Expression::NullCoalesce { .. }
            | Expression::Conditional { .. }
            | Expression::Group { .. }
            | Expression::Unary { .. }
            | Expression::Binary { .. }
            | Expression::Assignment { .. } => self.lower_expression_group_2(expression),
            Expression::Call { .. }
            | Expression::Postfix { .. } => self.lower_expression_group_3(expression),
        }
    }
}
